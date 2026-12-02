//! Top-level application: menus, toolbar, keyboard, files and panels.

use crate::dialogs::{self, Dialog, DialogResult};
use crate::document::Document;
use crate::editor::{Editor, Toggle};
use crate::panels::{self, PanelAction};
use crate::playback::Playback;
use crate::score_view::{ScoreAction, ScoreFrame, ScoreView};
use crate::settings::Settings;
use egui::{Key, KeyboardShortcut, Modifiers, RichText, vec2};
use std::path::{Path, PathBuf};
use tg_model::*;
use tg_player::Status;

/// What to do after the user confirmed discarding unsaved changes.
enum AfterDiscard {
    New,
    Open(Option<PathBuf>),
    Quit,
}

pub struct App {
    doc: Document,
    editor: Editor,
    playback: Playback,
    score: ScoreView,
    settings: Settings,
    dialog: Option<Dialog>,
    confirm: Option<AfterDiscard>,
    allow_close: bool,
    message: Option<(String, bool)>,
    last_title: String,
    /// Smoothed CPU time of one UI pass (shown in the status bar).
    ui_ms: f32,
}

const SETTINGS_KEY: &str = "rustguitar.settings";

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>) -> Self {
        let music_font = crate::fonts::install(&cc.egui_ctx);
        let mut settings: Settings = cc.storage.and_then(|s| eframe::get_value(s, SETTINGS_KEY)).unwrap_or_default();
        if settings.soundfont.as_ref().is_none_or(|p| !p.exists()) {
            settings.soundfont = Settings::find_soundfont();
        }
        cc.egui_ctx.set_visuals(if settings.dark { egui::Visuals::dark() } else { egui::Visuals::light() });

        let mut score = ScoreView::new(music_font);
        score.zoom = settings.zoom;
        score.show_notation = settings.show_notation;
        score.show_tab = settings.show_tab;
        score.follow = settings.follow;

        // Show the window first; the audio device and SoundFont come up
        // behind it (the SoundFont parses on its own thread).
        let mut playback = Playback::new();
        playback.metronome = settings.metronome;
        playback.count_in = settings.count_in;
        playback.open_output(settings.soundfont.clone(), settings.midi_port.clone());
        playback.player.set_master_volume(settings.master_volume);

        let mut app = App {
            doc: Document::new(Song::new_default(), None),
            editor: Editor::default(),
            playback,
            score,
            settings,
            dialog: None,
            confirm: None,
            allow_close: false,
            message: None,
            last_title: String::new(),
            ui_ms: 0.0,
        };
        if let Some(p) = open {
            app.open_path(&p);
        }
        app
    }

    fn notify(&mut self, text: impl Into<String>, error: bool) {
        let text = text.into();
        if error {
            log::error!("{text}");
        }
        self.message = Some((text, error));
    }

    // ---------------------------------------------------------------- files

    fn load_song(&mut self, song: Song, path: Option<PathBuf>) {
        self.playback.stop();
        self.doc = Document::new(song, path);
        self.editor = Editor::default();
        self.editor.caret.clamp(&self.doc.song);
        self.editor.sync_duration(&self.doc.song);
        self.playback.update_tracks(&self.doc.song);
    }

    fn open_path(&mut self, path: &Path) {
        let t = std::time::Instant::now();
        match tg_io::open(path) {
            Ok(song) => {
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                let summary = format!(
                    "Opened {} ({} tracks, {} measures) in {ms:.0} ms",
                    path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
                    song.tracks.len(),
                    song.headers.len()
                );
                self.load_song(song, Some(path.to_path_buf()));
                self.settings.add_recent(path);
                self.notify(summary, false);
            }
            Err(e) => self.notify(format!("Could not open {}: {e}", path.display()), true),
        }
    }

    fn open_dialog(&mut self) {
        let mut d = rfd::FileDialog::new().add_filter("Songs", tg_io::OPEN_EXTENSIONS).add_filter("All files", &["*"]);
        if let Some(dir) = &self.settings.last_dir {
            d = d.set_directory(dir);
        }
        if let Some(p) = d.pick_file() {
            self.open_path(&p);
        }
    }

    fn save(&mut self, save_as: bool) -> bool {
        let path = match (&self.doc.path, save_as) {
            (Some(p), false) if tg_io::SaveFormat::from_path(p).is_some() && !is_export_only(p) => p.clone(),
            _ => {
                let stem =
                    self.doc.path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| {
                        if self.doc.song.info.name.is_empty() { "untitled".into() } else { self.doc.song.info.name.clone() }
                    });
                let mut d = rfd::FileDialog::new()
                    .add_filter("TuxGuitar", &["tg"])
                    .add_filter("Guitar Pro 5", &["gp5"])
                    .add_filter("MIDI", &["mid"])
                    .set_file_name(format!("{stem}.tg"));
                if let Some(dir) = &self.settings.last_dir {
                    d = d.set_directory(dir);
                }
                match d.save_file() {
                    Some(p) => p,
                    None => return false,
                }
            }
        };
        match tg_io::save(&self.doc.song, &path) {
            Ok(()) => {
                if is_export_only(&path) {
                    self.notify(format!("Exported {}", path.display()), false);
                } else {
                    self.settings.add_recent(&path);
                    self.doc.mark_saved(path.clone());
                    self.notify(format!("Saved {}", path.display()), false);
                }
                true
            }
            Err(e) => {
                self.notify(format!("Could not save: {e}"), true);
                false
            }
        }
    }

    fn export(&mut self, ext: &str, name: &str) {
        let stem =
            self.doc.path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "song".into());
        if let Some(p) = rfd::FileDialog::new().add_filter(name, &[ext]).set_file_name(format!("{stem}.{ext}")).save_file() {
            match tg_io::save(&self.doc.song, &p) {
                Ok(()) => self.notify(format!("Exported {}", p.display()), false),
                Err(e) => self.notify(format!("Export failed: {e}"), true),
            }
        }
    }

    fn guard_discard(&mut self, then: AfterDiscard) {
        if self.doc.dirty {
            self.confirm = Some(then);
        } else {
            self.after_discard(then);
        }
    }

    fn after_discard(&mut self, then: AfterDiscard) {
        match then {
            AfterDiscard::New => self.load_song(Song::new_default(), None),
            AfterDiscard::Open(Some(p)) => self.open_path(&p),
            AfterDiscard::Open(None) => self.open_dialog(),
            AfterDiscard::Quit => self.allow_close = true,
        }
    }

    // ------------------------------------------------------------ transport

    fn toggle_play(&mut self) {
        if self.playback.is_playing() || self.playback.player.is_counting_in() {
            self.playback.pause();
        } else {
            let c = self.editor.caret;
            let tick = c.tick(&self.doc.song);
            let rev = self.doc.revision;
            self.playback.play_from(&self.doc.song, rev, c.measure, tick);
        }
    }

    fn stop(&mut self) {
        self.playback.stop();
    }

    // -------------------------------------------------------------- editing

    fn after_edit(&mut self) {
        self.editor.caret.clamp(&self.doc.song);
    }

    fn preview(&mut self, e: Option<crate::editor::Entered>) {
        if let Some(e) = e {
            self.playback.preview(&self.doc.song, e.track, e.string, e.fret);
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some() || self.confirm.is_some() || ctx.egui_wants_keyboard_input() {
            return;
        }
        let shortcut = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
        let ctrl = Modifiers::COMMAND;

        if shortcut(ctrl, Key::Z) {
            self.doc.undo();
            self.after_edit();
        }
        if shortcut(ctrl, Key::Y) || shortcut(ctrl | Modifiers::SHIFT, Key::Z) {
            self.doc.redo();
            self.after_edit();
        }
        if shortcut(ctrl, Key::S) {
            self.save(false);
        }
        if shortcut(ctrl, Key::O) {
            self.guard_discard(AfterDiscard::Open(None));
        }
        if shortcut(ctrl, Key::N) {
            self.guard_discard(AfterDiscard::New);
        }
        if shortcut(ctrl, Key::M) {
            let on = !self.playback.metronome;
            self.playback.set_metronome(on);
        }
        if shortcut(ctrl, Key::Num1) {
            self.editor.caret.voice = 0;
        }
        if shortcut(ctrl, Key::Num2) {
            self.editor.caret.voice = 1;
        }
        if shortcut(ctrl, Key::ArrowRight) {
            self.editor.move_measure(&self.doc.song, 1);
        }
        if shortcut(ctrl, Key::ArrowLeft) {
            self.editor.move_measure(&self.doc.song, -1);
        }

        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            match ev {
                egui::Event::Key { key, pressed: true, modifiers, .. } if !modifiers.command && !modifiers.alt => {
                    self.key(key, modifiers);
                }
                egui::Event::Text(t) => {
                    for ch in t.chars() {
                        match ch {
                            '+' => self.editor.change_duration(&mut self.doc, |d| Duration { value: d.value.shorter(), ..d }),
                            '-' => self.editor.change_duration(&mut self.doc, |d| Duration { value: d.value.longer(), ..d }),
                            '.' => self.editor.change_duration(&mut self.doc, |d| d.with_dots(!d.dotted, false)),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn key(&mut self, key: Key, m: Modifiers) {
        let song = self.doc.song.clone();
        let digit = match key {
            Key::Num0 => Some(0),
            Key::Num1 => Some(1),
            Key::Num2 => Some(2),
            Key::Num3 => Some(3),
            Key::Num4 => Some(4),
            Key::Num5 => Some(5),
            Key::Num6 => Some(6),
            Key::Num7 => Some(7),
            Key::Num8 => Some(8),
            Key::Num9 => Some(9),
            _ => None,
        };
        if let Some(d) = digit {
            let e = self.editor.type_digit(&mut self.doc, d);
            self.preview(e);
            return;
        }
        let toggle = |t| Some(t);
        let t = match key {
            Key::L => toggle(Toggle::Tie),
            Key::H => toggle(Toggle::Hammer),
            Key::S => toggle(Toggle::Slide),
            Key::B => toggle(Toggle::Bend),
            Key::V => toggle(Toggle::Vibrato),
            Key::P => toggle(Toggle::PalmMute),
            Key::X => toggle(Toggle::Dead),
            Key::G => toggle(Toggle::Ghost),
            Key::N => toggle(Toggle::NaturalHarmonic),
            Key::I => toggle(Toggle::LetRing),
            Key::A => toggle(Toggle::Accent),
            Key::W => toggle(Toggle::TremoloBar),
            _ => None,
        };
        if let Some(t) = t {
            self.editor.toggle(&mut self.doc, t);
            return;
        }
        match key {
            Key::Space => self.toggle_play(),
            Key::Escape => self.stop(),
            Key::ArrowRight => {
                if self.editor.at_song_end(&song) {
                    self.editor.append_measure(&mut self.doc);
                } else {
                    self.editor.move_beat(&song, 1);
                }
            }
            Key::ArrowLeft => self.editor.move_beat(&song, -1),
            Key::ArrowUp => self.editor.move_string(&song, -1),
            Key::ArrowDown => self.editor.move_string(&song, 1),
            Key::Home => {
                self.editor.caret.measure = 0;
                self.editor.caret.beat = 0;
            }
            Key::End => {
                self.editor.caret.measure = song.headers.len().saturating_sub(1);
                self.editor.caret.beat = 0;
            }
            Key::PageDown => self.editor.move_measure(&song, 4),
            Key::PageUp => self.editor.move_measure(&song, -4),
            Key::Insert => self.editor.insert_beat(&mut self.doc),
            Key::Delete | Key::Backspace => self.editor.delete_note(&mut self.doc),
            Key::Plus | Key::Equals if !m.shift => {}
            _ => {}
        }
    }

    // --------------------------------------------------------------- panels

    fn apply_panel(&mut self, a: PanelAction) {
        match a {
            PanelAction::Duration(d) => self.editor.set_duration(&mut self.doc, d),
            PanelAction::Toggle(t) => self.editor.toggle(&mut self.doc, t),
            PanelAction::Velocity(v) => self.editor.set_velocity(&mut self.doc, v),
            PanelAction::Stroke(d) => self.editor.set_stroke(&mut self.doc, d),
            PanelAction::Voice(v) => self.editor.caret.voice = v,
            PanelAction::SelectTrack(t) => {
                self.editor.caret.track = t;
                self.editor.caret.clamp(&self.doc.song);
            }
            PanelAction::SelectMeasure(m) => {
                self.editor.caret.measure = m;
                self.editor.caret.beat = 0;
                self.editor.caret.clamp(&self.doc.song);
                if self.playback.is_playing() {
                    let tick = self.doc.song.headers[m].start;
                    let rev = self.doc.revision;
                    self.playback.play_from(&self.doc.song, rev, m, tick);
                }
            }
            PanelAction::Fret { string, fret } => {
                let e = self.editor.set_fret(&mut self.doc, string, fret);
                self.preview(e);
            }
            PanelAction::TrackMute(t, on) => {
                self.doc.tweak(|s| s.tracks[t].mute = on);
                self.playback.update_tracks(&self.doc.song);
            }
            PanelAction::TrackSolo(t, on) => {
                self.doc.tweak(|s| s.tracks[t].solo = on);
                self.playback.update_tracks(&self.doc.song);
            }
            PanelAction::ChannelVolume(id, v) => {
                self.doc.tweak(|s| {
                    if let Some(c) = s.channel_mut(id) {
                        c.volume = v
                    }
                });
                self.live_cc(id, tg_midi::message::cc::VOLUME, v);
            }
            PanelAction::ChannelBalance(id, v) => {
                self.doc.tweak(|s| {
                    if let Some(c) = s.channel_mut(id) {
                        c.balance = v
                    }
                });
                self.live_cc(id, tg_midi::message::cc::BALANCE, v);
            }
            PanelAction::TrackProperties(t) => self.open_track_dialog(t),
            PanelAction::AddTrack => self.add_track(),
            PanelAction::InsertBeat => self.editor.insert_beat(&mut self.doc),
            PanelAction::DeleteNote => self.editor.delete_note(&mut self.doc),
        }
    }

    /// Mixer moves are heard immediately, without waiting for a rebuild.
    fn live_cc(&mut self, channel_id: u16, controller: u8, value: u8) {
        let route = self.playback.player.sequence().router.route(channel_id);
        for ch in [route.main, route.effect] {
            self.playback.player.send_now(tg_midi::MidiMessage::ControlChange { channel: ch, controller, value });
        }
    }

    fn add_track(&mut self) {
        self.doc.edit_song("Add track", |s| {
            let id = s.next_channel_id();
            s.channels.push(Channel::new(id, 25));
            let mut t = Track::new(format!("Track {}", s.tracks.len() + 1), id, &tg_model::tuning::GUITAR_STANDARD);
            let palette = [
                Color::rgb(220, 50, 50),
                Color::rgb(50, 120, 220),
                Color::rgb(40, 160, 80),
                Color::rgb(200, 130, 30),
                Color::rgb(150, 60, 190),
            ];
            t.color = palette[s.tracks.len() % palette.len()];
            for h in &s.headers {
                let mut m = Measure::default();
                fill_with_rests(&mut m, h.start, h.length());
                t.measures.push(m);
            }
            s.tracks.push(t);
            true
        });
        self.editor.caret.track = self.doc.song.tracks.len() - 1;
        self.editor.caret.clamp(&self.doc.song);
        self.playback.update_tracks(&self.doc.song);
    }

    fn remove_track(&mut self) {
        let t = self.editor.caret.track;
        if self.doc.song.tracks.len() <= 1 {
            return;
        }
        self.doc.edit_song("Remove track", |s| {
            let id = s.tracks.remove(t).channel_id;
            if !s.tracks.iter().any(|tr| tr.channel_id == id) {
                s.channels.retain(|c| c.id != id);
            }
            true
        });
        self.editor.caret.clamp(&self.doc.song);
        self.playback.update_tracks(&self.doc.song);
    }

    fn open_track_dialog(&mut self, t: usize) {
        let track = self.doc.song.tracks[t].clone();
        let channel = self.doc.song.channel(track.channel_id).cloned().unwrap_or_else(|| Channel::new(track.channel_id, 25));
        self.dialog = Some(Dialog::Track { index: t, draft: track, channel });
    }

    fn apply_dialog(&mut self, r: DialogResult) {
        match r {
            DialogResult::SongInfo(info) => {
                self.doc.edit_song("Song properties", |s| {
                    s.info = info;
                    true
                });
            }
            DialogResult::Track { index, draft, channel } => {
                self.doc.edit_song("Track properties", |s| {
                    // keep notes inside the new string count
                    let strings = draft.strings.len() as u8;
                    let mut draft = draft;
                    for m in &mut draft.measures {
                        for b in &mut m.beats {
                            for v in &mut b.voices {
                                v.notes.retain(|n| n.string <= strings);
                            }
                        }
                    }
                    s.tracks[index] = draft;
                    match s.channel_mut(channel.id) {
                        Some(c) => *c = channel,
                        None => s.channels.push(channel),
                    }
                    true
                });
                self.editor.caret.clamp(&self.doc.song);
            }
            DialogResult::Tempo { measure, bpm, to_end } => {
                self.doc.edit_song("Tempo", |s| {
                    let old = s.headers[measure].tempo;
                    for i in measure..s.headers.len() {
                        if i > measure && (!to_end || s.headers[i].tempo != old) {
                            break;
                        }
                        s.headers[i].tempo = Tempo::quarter(bpm);
                    }
                    true
                });
            }
            DialogResult::TimeSignature { measure, ts, to_end } => {
                self.doc.edit_song("Time signature", |s| {
                    s.set_time_signature(measure, ts, to_end);
                    true
                });
                self.after_edit();
            }
            DialogResult::KeySignature { measure, key, clef, to_end } => {
                let t = self.editor.caret.track;
                self.doc.edit_song("Key signature", |s| {
                    let n = s.headers.len();
                    let end = if to_end { n } else { measure + 1 };
                    for m in &mut s.tracks[t].measures[measure..end] {
                        m.key_signature = key;
                        m.clef = clef;
                    }
                    true
                });
            }
            DialogResult::Repeat { measure, open, close, alternatives } => {
                self.doc.edit_song("Repeat", |s| {
                    let h = &mut s.headers[measure];
                    h.repeat_open = open;
                    h.repeat_close = close;
                    h.repeat_alternative = alternatives;
                    true
                });
            }
            DialogResult::Marker { measure, marker } => {
                self.doc.edit_song("Marker", |s| {
                    s.headers[measure].marker = marker;
                    true
                });
            }
            DialogResult::BeatText(text) => self.editor.set_beat_text(&mut self.doc, text),
        }
    }

    // ----------------------------------------------------------------- menus

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.button("New            Ctrl+N").clicked() {
                    self.guard_discard(AfterDiscard::New);
                }
                if ui.button("Open…          Ctrl+O").clicked() {
                    self.guard_discard(AfterDiscard::Open(None));
                }
                ui.menu_button("Open recent", |ui| {
                    let recent = self.settings.recent.clone();
                    if recent.is_empty() {
                        ui.weak("No recent files");
                    }
                    for p in recent {
                        if ui.button(p.display().to_string()).clicked() {
                            self.guard_discard(AfterDiscard::Open(Some(p)));
                        }
                    }
                });
                ui.separator();
                if ui.button("Save           Ctrl+S").clicked() {
                    self.save(false);
                }
                if ui.button("Save as…").clicked() {
                    self.save(true);
                }
                ui.menu_button("Export", |ui| {
                    if ui.button("MIDI (.mid)").clicked() {
                        self.export("mid", "MIDI");
                    }
                    if ui.button("Guitar Pro 5 (.gp5)").clicked() {
                        self.export("gp5", "Guitar Pro 5");
                    }
                });
                ui.separator();
                if ui.button("Quit").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("Edit", |ui| {
                let undo = self.doc.undo_label().map(|l| format!("Undo {l}")).unwrap_or_else(|| "Undo".into());
                if ui.add_enabled(self.doc.can_undo(), egui::Button::new(format!("{undo}   Ctrl+Z"))).clicked() {
                    self.doc.undo();
                    self.after_edit();
                }
                let redo = self.doc.redo_label().map(|l| format!("Redo {l}")).unwrap_or_else(|| "Redo".into());
                if ui.add_enabled(self.doc.can_redo(), egui::Button::new(format!("{redo}   Ctrl+Y"))).clicked() {
                    self.doc.redo();
                    self.after_edit();
                }
                ui.separator();
                ui.radio_value(&mut self.editor.caret.voice, 0, "Voice 1   Ctrl+1");
                ui.radio_value(&mut self.editor.caret.voice, 1, "Voice 2   Ctrl+2");
            });
            ui.menu_button("Composition", |ui| {
                let m = self.editor.caret.measure;
                if ui.button("Song properties…").clicked() {
                    self.dialog = Some(Dialog::SongInfo(self.doc.song.info.clone()));
                }
                if ui.button("Tempo…").clicked() {
                    let bpm = self.doc.song.headers[m].tempo.quarter_bpm() as f32;
                    self.dialog = Some(Dialog::Tempo { measure: m, bpm, to_end: true });
                }
                if ui.button("Time signature…").clicked() {
                    let ts = self.doc.song.headers[m].time_signature;
                    self.dialog =
                        Some(Dialog::TimeSignature { measure: m, numerator: ts.numerator, denominator: ts.denominator, to_end: true });
                }
                if ui.button("Key signature / clef…").clicked() {
                    let mm = &self.doc.song.tracks[self.editor.caret.track].measures[m];
                    self.dialog = Some(Dialog::KeySignature { measure: m, key: mm.key_signature, clef: mm.clef, to_end: true });
                }
                if ui.button("Repeats / endings…").clicked() {
                    let h = &self.doc.song.headers[m];
                    self.dialog =
                        Some(Dialog::Repeat { measure: m, open: h.repeat_open, close: h.repeat_close, alternatives: h.repeat_alternative });
                }
                if ui.button("Marker…").clicked() {
                    let mk = self.doc.song.headers[m].marker.clone();
                    let (title, color) =
                        mk.map(|k| (k.title, [k.color.r, k.color.g, k.color.b])).unwrap_or_else(|| (String::new(), [220, 30, 30]));
                    self.dialog = Some(Dialog::Marker { measure: m, title, color });
                }
                let mut lb = self.doc.song.headers[m].line_break;
                if ui.checkbox(&mut lb, "Line break after this measure").changed() {
                    self.doc.edit_song("Line break", |s| {
                        s.headers[m].line_break = lb;
                        true
                    });
                }
            });
            ui.menu_button("Track", |ui| {
                if ui.button("Add track").clicked() {
                    self.add_track();
                }
                if ui.add_enabled(self.doc.song.tracks.len() > 1, egui::Button::new("Remove track")).clicked() {
                    self.remove_track();
                }
                if ui.button("Properties / tuning…").clicked() {
                    self.open_track_dialog(self.editor.caret.track);
                }
            });
            ui.menu_button("Measure", |ui| {
                let m = self.editor.caret.measure;
                if ui.button("Add measure at end").clicked() {
                    self.editor.append_measure(&mut self.doc);
                }
                if ui.button("Insert measure before").clicked() {
                    self.doc.edit_song("Insert measure", |s| {
                        s.insert_measure(m);
                        true
                    });
                    self.after_edit();
                }
                if ui.add_enabled(self.doc.song.headers.len() > 1, egui::Button::new("Remove measure")).clicked() {
                    self.doc.edit_song("Remove measure", |s| {
                        s.remove_measure(m);
                        true
                    });
                    self.after_edit();
                }
                if ui.button("Clear measure (this track)").clicked() {
                    let t = self.editor.caret.track;
                    self.doc.edit_track("Clear measure", t, |s| {
                        let h = s.headers[m].clone();
                        fill_with_rests(&mut s.tracks[t].measures[m], h.start, h.length());
                        true
                    });
                    self.after_edit();
                }
            });
            ui.menu_button("Beat", |ui| {
                if ui.button("Insert rest   Insert").clicked() {
                    self.editor.insert_beat(&mut self.doc);
                }
                if ui.button("Delete        Delete").clicked() {
                    self.editor.delete_note(&mut self.doc);
                }
                if ui.button("Text…").clicked() {
                    let text = self.doc.song.beat(self.editor.caret.beat_ref()).and_then(|b| b.text.clone()).unwrap_or_default();
                    self.dialog = Some(Dialog::BeatText { text });
                }
            });
            ui.menu_button("Player", |ui| {
                if ui.button("Play / pause   Space").clicked() {
                    self.toggle_play();
                }
                if ui.button("Stop           Esc").clicked() {
                    self.stop();
                }
                ui.separator();
                let mut met = self.playback.metronome;
                if ui.checkbox(&mut met, "Metronome   Ctrl+M").changed() {
                    self.playback.set_metronome(met);
                }
                ui.checkbox(&mut self.playback.count_in, "Count-in");
                let mut looping = self.playback.loop_range.is_some();
                if ui.checkbox(&mut looping, "Loop current measure(s)").changed() {
                    let m = self.editor.caret.measure;
                    self.playback.loop_range = looping.then_some((m, m));
                }
                ui.horizontal(|ui| {
                    ui.label("Transpose");
                    ui.add(egui::DragValue::new(&mut self.playback.transpose).range(-12..=12));
                });
                ui.separator();
                ui.label(RichText::new("Output").strong());
                let synth_selected = self.settings.midi_port.is_none();
                if ui.radio(synth_selected, "Built-in synthesizer (SoundFont)").clicked() {
                    self.settings.midi_port = None;
                    self.reopen_output();
                }
                for port in tg_player::list_ports() {
                    let sel = self.settings.midi_port.as_deref() == Some(port.as_str());
                    if ui.radio(sel, format!("MIDI: {port}")).clicked() {
                        self.settings.midi_port = Some(port);
                        self.reopen_output();
                    }
                }
                if ui.button("Choose SoundFont…").clicked()
                    && let Some(p) = rfd::FileDialog::new().add_filter("SoundFont", &["sf2"]).pick_file()
                {
                    self.settings.soundfont = Some(p);
                    self.settings.midi_port = None;
                    self.reopen_output();
                }
                if ui.add(egui::Slider::new(&mut self.settings.master_volume, 0.0..=1.0).text("Volume")).changed() {
                    self.playback.player.set_master_volume(self.settings.master_volume);
                }
                if ui.button("All notes off (panic)").clicked() {
                    self.playback.player.panic();
                }
            });
            ui.menu_button("View", |ui| {
                ui.checkbox(&mut self.score.show_notation, "Standard notation");
                ui.checkbox(&mut self.score.show_tab, "Tablature");
                ui.checkbox(&mut self.settings.show_fretboard, "Fretboard");
                ui.checkbox(&mut self.score.follow, "Follow playback");
                ui.horizontal(|ui| {
                    ui.label("Zoom");
                    ui.add(egui::Slider::new(&mut self.score.zoom, 0.5..=2.5).step_by(0.05));
                });
                if ui.checkbox(&mut self.settings.dark, "Dark mode").changed() {
                    ui.ctx().set_visuals(if self.settings.dark { egui::Visuals::dark() } else { egui::Visuals::light() });
                }
            });
            ui.menu_button("Help", |ui| {
                if ui.button("Keyboard shortcuts").clicked() {
                    self.dialog = Some(Dialog::Shortcuts);
                }
                if ui.button("About").clicked() {
                    self.dialog = Some(Dialog::About);
                }
            });
        });
    }

    fn reopen_output(&mut self) {
        self.playback.stop();
        let sf = self.settings.soundfont.clone();
        let port = self.settings.midi_port.clone();
        self.playback.open_output(sf, port);
        self.playback.player.set_master_volume(self.settings.master_volume);
        self.playback.update_tracks(&self.doc.song);
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let b = |ui: &mut egui::Ui, s: &str, tip: &str| {
                ui.add(egui::Button::new(RichText::new(s).size(16.0)).min_size(vec2(28.0, 26.0))).on_hover_text(tip).clicked()
            };
            if b(ui, "🗋", "New (Ctrl+N)") {
                self.guard_discard(AfterDiscard::New);
            }
            if b(ui, "🗁", "Open (Ctrl+O)") {
                self.guard_discard(AfterDiscard::Open(None));
            }
            if b(ui, "💾", "Save (Ctrl+S)") {
                self.save(false);
            }
            ui.separator();
            if ui
                .add_enabled(self.doc.can_undo(), egui::Button::new(RichText::new("⟲").size(16.0)))
                .on_hover_text("Undo (Ctrl+Z)")
                .clicked()
            {
                self.doc.undo();
                self.after_edit();
            }
            if ui
                .add_enabled(self.doc.can_redo(), egui::Button::new(RichText::new("⟳").size(16.0)))
                .on_hover_text("Redo (Ctrl+Y)")
                .clicked()
            {
                self.doc.redo();
                self.after_edit();
            }
            ui.separator();
            if b(ui, "⏮", "First measure") {
                self.editor.caret.measure = 0;
                self.editor.caret.beat = 0;
                if self.playback.is_playing() {
                    let rev = self.doc.revision;
                    self.playback.play_from(&self.doc.song, rev, 0, 0);
                }
            }
            if b(ui, "⏪", "Previous measure") {
                self.editor.move_measure(&self.doc.song.clone(), -1);
            }
            let playing = self.playback.is_playing() || self.playback.player.is_counting_in();
            if b(ui, if playing { "⏸" } else { "▶" }, "Play / pause (Space)") {
                self.toggle_play();
            }
            if b(ui, "⏹", "Stop (Esc)") {
                self.stop();
            }
            if b(ui, "⏩", "Next measure") {
                self.editor.move_measure(&self.doc.song.clone(), 1);
            }
            ui.separator();
            let t = self.playback.elapsed();
            let total = self.playback.length();
            ui.label(RichText::new(format!("{} / {}", clock(t), clock(total))).monospace().size(15.0));
            let m = self.playback.score_position(&self.doc.song).map(|(m, _)| m).unwrap_or(self.editor.caret.measure);
            let bpm = self.doc.song.headers.get(m).map(|h| h.tempo.quarter_bpm()).unwrap_or(120.0) * self.playback.player.speed();
            ui.label(RichText::new(format!("♩ = {bpm:.0}")).size(14.0));
            ui.separator();
            let mut met = self.playback.metronome;
            if ui.toggle_value(&mut met, "🔔").on_hover_text("Metronome (Ctrl+M)").changed() {
                self.playback.set_metronome(met);
            }
            ui.toggle_value(&mut self.playback.count_in, "1234").on_hover_text("Count-in before playing");
            let mut looping = self.playback.loop_range.is_some();
            if ui.toggle_value(&mut looping, "🔁").on_hover_text("Loop the current measure (Player menu)").changed() {
                let m = self.editor.caret.measure;
                self.playback.loop_range = looping.then_some((m, m));
            }
            if let Some((a, b)) = &mut self.playback.loop_range {
                let n = self.doc.song.headers.len();
                ui.label("from");
                ui.add(egui::DragValue::new(a).range(0..=n - 1).custom_formatter(|v, _| format!("{}", v as usize + 1)));
                ui.label("to");
                let min = *a;
                ui.add(egui::DragValue::new(b).range(min..=n - 1).custom_formatter(|v, _| format!("{}", v as usize + 1)));
                if *b < *a {
                    *b = *a;
                }
            }
            ui.separator();
            let mut speed = (self.playback.player.speed() * 100.0) as f32;
            if ui
                .add(egui::Slider::new(&mut speed, 25.0..=200.0).suffix("%").text("speed"))
                .on_hover_text("Playback speed (no rebuild, applies instantly)")
                .changed()
            {
                self.playback.player.set_speed(speed as f64 / 100.0);
            }
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            match self.playback.status() {
                Status::Loading(s) => {
                    ui.spinner();
                    ui.label(s);
                }
                Status::Ready(s) => {
                    ui.label(format!("🔊 {s}"));
                }
                Status::Error(s) => {
                    ui.colored_label(egui::Color32::from_rgb(220, 60, 60), format!("⚠ {s}"));
                }
            }
            ui.separator();
            let c = self.editor.caret;
            let song = &self.doc.song;
            ui.label(format!(
                "Track {} · Measure {}/{} · Beat {} · String {} · Voice {}",
                c.track + 1,
                c.measure + 1,
                song.headers.len(),
                c.beat + 1,
                c.string,
                c.voice + 1
            ));
            if let Some(n) = song.note(c.beat_ref(), c.voice, c.string) {
                if song.track_is_percussion(c.track) {
                    ui.label(format!("· {}", tg_model::gm::drum_name(n.fret)));
                } else {
                    ui.label(format!("· {}", tg_model::gm::note_name(song.tracks[c.track].note_pitch(n))));
                }
            }
            if let Some((msg, err)) = &self.message {
                ui.separator();
                if *err {
                    ui.colored_label(egui::Color32::from_rgb(220, 60, 60), msg);
                } else {
                    ui.label(msg);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.weak(format!("UI {:.1} ms · sequence built in {:.1} ms", self.ui_ms, self.playback.last_build_ms));
            });
        });
    }
}

fn is_export_only(p: &Path) -> bool {
    matches!(tg_io::SaveFormat::from_path(p), Some(tg_io::SaveFormat::Midi))
}

fn clock(s: f64) -> String {
    let s = s.max(0.0);
    format!("{}:{:04.1}", (s / 60.0) as u32, s % 60.0)
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // housekeeping that must run even when nothing is drawn
        let song = self.doc.song.clone();
        self.playback.sync(&song, self.doc.revision);
        if self.playback.poll(&song) && self.playback.loop_range.is_none() {
            // reached the end
        }
        self.playback.tick_preview();
        if self.playback.is_playing() || self.playback.player.is_counting_in() {
            ctx.request_repaint();
        } else if matches!(self.playback.status(), Status::Loading(_)) || self.playback.is_stale(self.doc.revision) {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }

        // window close with unsaved changes
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close && self.doc.dirty {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm = Some(AfterDiscard::Quit);
        }
        if self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        // files dropped on the window
        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if let Some(p) = dropped.into_iter().next() {
            self.guard_discard(AfterDiscard::Open(Some(p)));
        }
        let title = format!("RustGuitar - {}", self.doc.title());
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
        // Ctrl+wheel zoom
        let (zoom_delta, _) = ctx.input(|i| (i.zoom_delta(), ()));
        if zoom_delta != 1.0 {
            self.score.zoom = (self.score.zoom * zoom_delta).clamp(0.5, 2.5);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let t0 = std::time::Instant::now();
        let ctx = ui.ctx().clone();
        self.handle_keys(&ctx);

        egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
        egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));

        let song = self.doc.song.clone();
        let play = if self.playback.is_playing() { self.playback.score_position(&song) } else { None };
        let mut actions = Vec::new();

        egui::Panel::bottom("tracks").resizable(true).default_size(150.0).min_size(60.0).show(ui, |ui| {
            panels::tracks(ui, &song, self.editor.caret.track, self.editor.caret.measure, play.map(|p| p.0), &mut actions);
        });
        if self.settings.show_fretboard && !song.track_is_percussion(self.editor.caret.track) {
            let fret_h = song.tracks[self.editor.caret.track].strings.len() as f32 * 16.0 + 26.0;
            egui::Panel::bottom("fretboard").resizable(false).exact_size(fret_h).show(ui, |ui| {
                let c = self.editor.caret;
                let track = &song.tracks[c.track];
                let current: Vec<(u8, u8)> = song
                    .beat(c.beat_ref())
                    .map(|b| b.voices[c.voice].notes.iter().map(|n| (n.string, n.fret)).collect())
                    .unwrap_or_default();
                let sounding = if let Some((m, t)) = play {
                    let mm = &track.measures[m];
                    mm.beat_index_covering(t).map(|bi| mm.beats[bi].notes().map(|n| (n.string, n.fret)).collect()).unwrap_or_default()
                } else {
                    Vec::new()
                };
                let shown = if play.is_some() { Vec::new() } else { current };
                panels::fretboard(ui, track, &shown, &sounding, c.string, &mut actions);
            });
        }
        egui::Panel::left("palette").resizable(true).default_size(190.0).show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| panels::palette(ui, &song, &self.editor, &mut actions));
        });

        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            let frame = ScoreFrame {
                song: &song,
                revision: self.doc.revision,
                caret: self.editor.caret,
                play,
                playing: play.is_some(),
                dark: self.settings.dark,
            };
            if let Some(ScoreAction::SetCaret { measure, beat, string }) = self.score.ui(ui, &frame) {
                self.editor.caret.measure = measure;
                self.editor.caret.beat = beat;
                if let Some(s) = string {
                    self.editor.caret.string = s;
                }
                self.editor.caret.clamp(&self.doc.song);
                self.editor.sync_duration(&self.doc.song);
                self.editor.fret_input.reset();
            }
        });

        for a in actions {
            self.apply_panel(a);
        }

        // dialogs
        if let Some(mut d) = self.dialog.take() {
            let mut close = false;
            if let Some(r) = dialogs::show(&ctx, &mut d, &mut close) {
                self.apply_dialog(r);
            }
            if !close {
                self.dialog = Some(d);
            }
        }
        if let Some(then) = self.confirm.take() {
            let mut keep = true;
            egui::Window::new("Unsaved changes").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(
                &ctx,
                |ui| {
                    ui.label(format!("Save changes to {}?", self.doc.title().trim_end_matches(" *")));
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() {
                            keep = false;
                            if self.save(false) {
                                self.confirm = Some(then_clone(&then));
                            }
                        }
                        if ui.button("Don't save").clicked() {
                            keep = false;
                            self.doc.dirty = false;
                            self.confirm = Some(then_clone(&then));
                        }
                        if ui.button("Cancel").clicked() {
                            keep = false;
                        }
                    });
                },
            );
            if keep {
                self.confirm = Some(then);
            } else if let Some(next) = self.confirm.take() {
                self.after_discard(next);
            }
        }

        // remember view settings
        self.settings.zoom = self.score.zoom;
        self.settings.show_notation = self.score.show_notation;
        self.settings.show_tab = self.score.show_tab;
        self.settings.follow = self.score.follow;
        self.settings.metronome = self.playback.metronome;
        self.settings.count_in = self.playback.count_in;
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        self.ui_ms = if self.ui_ms == 0.0 { ms } else { self.ui_ms * 0.9 + ms * 0.1 };
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, SETTINGS_KEY, &self.settings);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.playback.stop();
    }
}

fn then_clone(a: &AfterDiscard) -> AfterDiscard {
    match a {
        AfterDiscard::New => AfterDiscard::New,
        AfterDiscard::Open(p) => AfterDiscard::Open(p.clone()),
        AfterDiscard::Quit => AfterDiscard::Quit,
    }
}
