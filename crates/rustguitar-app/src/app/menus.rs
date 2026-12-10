//! Menu contents. `menus` adds the top-level menu buttons to whatever `Ui`
//! it is given: inline in a wide top bar, or nested inside the ☰ popup when
//! the window is narrow.

use super::{AfterDiscard, App};
use crate::dialogs::Dialog;
use crate::ui_kit;
use egui::{Button, Ui};
use tg_model::*;

/// A menu entry with a right-aligned shortcut.
fn item(ui: &mut Ui, label: &str, shortcut: &str) -> bool {
    ui.add(Button::new(label).shortcut_text(shortcut)).clicked()
}

fn item_enabled(ui: &mut Ui, enabled: bool, label: &str, shortcut: &str) -> bool {
    ui.add_enabled(enabled, Button::new(label).shortcut_text(shortcut)).clicked()
}

impl App {
    pub(super) fn menus(&mut self, ui: &mut Ui) {
        ui.menu_button("File", |ui| self.file_menu(ui));
        ui.menu_button("Edit", |ui| self.edit_menu(ui));
        ui.menu_button("Song", |ui| self.song_menu(ui));
        ui.menu_button("Track", |ui| self.track_menu(ui));
        ui.menu_button("Measure", |ui| self.measure_menu(ui));
        ui.menu_button("Beat", |ui| self.beat_menu(ui));
        ui.menu_button("Player", |ui| self.player_menu(ui));
        ui.menu_button("Tools", |ui| {
            if item(ui, "Tuner…", "Ctrl+T") {
                self.toggle_tuner();
                ui.close();
            }
            if item(ui, "Chord editor…", "C") {
                self.open_chord_editor();
                ui.close();
            }
            if item(ui, "Lyrics…", "Shift+Y") {
                self.open_lyrics_panel();
                ui.close();
            }
        });
        ui.menu_button("View", |ui| self.view_menu(ui));
        ui.menu_button("Help", |ui| {
            if item(ui, "Keyboard shortcuts", "") {
                self.dialog = Some(Dialog::Shortcuts);
            }
            ui.separator();
            if item(ui, "Check for updates…", "") {
                self.services.open_updater();
            }
            if item(ui, "Support RustGuitar…", "") {
                self.services.open_support();
            }
            ui.separator();
            if item(ui, "About RustGuitar", "") {
                self.dialog = Some(Dialog::About);
            }
        });
    }

    fn file_menu(&mut self, ui: &mut Ui) {
        if item(ui, "New", "Ctrl+N") {
            self.guard_discard(AfterDiscard::New);
        }
        if item(ui, "Open…", "Ctrl+O") {
            self.guard_discard(AfterDiscard::Open(None));
        }
        ui.menu_button("Open recent", |ui| {
            let recent = self.settings.recent.clone();
            if recent.is_empty() {
                ui.weak("No recent files");
            }
            for p in recent {
                let name = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string());
                if ui.button(name).on_hover_text(p.display().to_string()).clicked() {
                    self.guard_discard(AfterDiscard::Open(Some(p)));
                }
            }
        });
        ui.separator();
        if item(ui, "Save", "Ctrl+S") {
            self.save(false);
        }
        if item(ui, "Save as…", "") {
            self.save(true);
        }
        if item(ui, "Import audio track…", "") {
            self.import_audio_dialog();
            ui.close();
        }
        if item(ui, "Save project…", "") {
            self.save_project();
            ui.close();
        }
        ui.separator();
        if item(ui, "Print…", "Ctrl+P") {
            self.open_print();
            ui.close();
        }
        ui.menu_button("Export", |ui| {
            if item(ui, "MIDI (.mid)", "") {
                self.export("mid", "MIDI");
            }
            if item(ui, "Guitar Pro 7/8 (.gp)", "") {
                self.export("gp", "Guitar Pro 7/8");
            }
            if item(ui, "Guitar Pro 5 (.gp5)", "") {
                self.export("gp5", "Guitar Pro 5");
            }
            if item(ui, "Audio: stems and mix (WAV, FLAC)…", "") {
                self.open_audio_export();
                ui.close();
            }
            if item(ui, "MusicXML (.musicxml)", "") {
                self.export("musicxml", "MusicXML");
            }
            if item(ui, "SVG (.svg)…", "") {
                self.export_svg();
                ui.close();
            }
            if item(ui, "ASCII tablature (.txt)", "") {
                self.export("txt", "ASCII tablature");
            }
            if item(ui, "LilyPond (.ly)", "") {
                self.export("ly", "LilyPond");
            }
            if item(ui, "PDF…", "") {
                self.open_print();
            }
        });
        ui.separator();
        if item(ui, "Quit", "Alt+F4") {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn edit_menu(&mut self, ui: &mut Ui) {
        let undo = self.doc.undo_label().map(|l| format!("Undo {l}")).unwrap_or_else(|| "Undo".into());
        if item_enabled(ui, self.doc.can_undo(), &undo, "Ctrl+Z") {
            self.doc.undo();
            self.after_edit();
        }
        let redo = self.doc.redo_label().map(|l| format!("Redo {l}")).unwrap_or_else(|| "Redo".into());
        if item_enabled(ui, self.doc.can_redo(), &redo, "Ctrl+Y") {
            self.doc.redo();
            self.after_edit();
        }
        ui.separator();
        let selected = self.editor.span(&self.doc.song).is_some();
        if item_enabled(ui, selected, "Cut", "Ctrl+X") {
            self.copy(ui.ctx(), true);
        }
        if item_enabled(ui, selected, "Copy", "Ctrl+C") {
            self.copy(ui.ctx(), false);
        }
        let paste = self.editor.clipboard_summary().map(|s| format!("Paste {s}")).unwrap_or_else(|| "Paste".into());
        if item_enabled(ui, self.editor.clipboard.is_some(), &paste, "Ctrl+V") {
            self.paste();
        }
        if item_enabled(ui, self.editor.clipboard.is_some(), "Paste special…", "Ctrl+Shift+V") {
            self.dialog = Some(Dialog::PasteSpecial(PasteOptions::default()));
        }
        if item_enabled(ui, selected, "Delete selection", "Del") {
            self.editor.delete_selection(&mut self.doc);
        }
        if item(ui, "Select all measures", "Ctrl+A") {
            self.editor.select_all(&self.doc.song);
        }
        ui.weak("Shift+arrows select beats,\nCtrl+Shift+arrows whole measures");
        ui.separator();
        ui.radio_value(&mut self.editor.caret.voice, 0, "Voice 1");
        ui.radio_value(&mut self.editor.caret.voice, 1, "Voice 2");
    }

    fn song_menu(&mut self, ui: &mut Ui) {
        let m = self.editor.caret.measure;
        if item(ui, "Song properties…", "") {
            self.dialog = Some(Dialog::SongInfo(self.doc.song.info.clone()));
        }
        ui.separator();
        if item(ui, "Tempo…", "") {
            let bpm = self.doc.song.headers[m].tempo.quarter_bpm() as f32;
            self.dialog = Some(Dialog::Tempo { measure: m, bpm, to_end: true });
        }
        if item(ui, "Time signature…", "") {
            let ts = self.doc.song.headers[m].time_signature;
            self.dialog = Some(Dialog::TimeSignature { measure: m, numerator: ts.numerator, denominator: ts.denominator, to_end: true });
        }
        if item(ui, "Key signature / clef…", "") {
            let mm = &self.doc.song.tracks[self.editor.caret.track].measures[m];
            self.dialog = Some(Dialog::KeySignature { measure: m, key: mm.key_signature, clef: mm.clef, to_end: true });
        }
        if item(ui, "Repeats / endings…", "") {
            let h = &self.doc.song.headers[m];
            self.dialog =
                Some(Dialog::Repeat { measure: m, open: h.repeat_open, close: h.repeat_close, alternatives: h.repeat_alternative });
        }
        if item(ui, "Marker…", "") {
            let mk = self.doc.song.headers[m].marker.clone();
            let (title, color) = mk.map(|k| (k.title, [k.color.r, k.color.g, k.color.b])).unwrap_or_else(|| (String::new(), [220, 30, 30]));
            self.dialog = Some(Dialog::Marker { measure: m, title, color });
        }
        let mut lb = self.doc.song.headers[m].line_break;
        if ui.checkbox(&mut lb, "Line break after this measure").changed() {
            self.doc.edit_song("Line break", |s| {
                s.headers[m].line_break = lb;
                true
            });
        }
    }

    fn track_menu(&mut self, ui: &mut Ui) {
        if item(ui, "Add track", "") {
            self.add_track();
        }
        if item_enabled(ui, self.doc.song.tracks.len() > 1, "Remove track", "") {
            self.remove_track(self.editor.caret.track);
        }
        ui.separator();
        if item(ui, "Lyrics…", "Shift+Y") {
            self.open_lyrics_panel();
            ui.close();
        }
        if item(ui, "Amp & tone…", "") {
            self.open_amp_window();
            ui.close();
        }
        if item(ui, "Properties / tuning…", "") {
            self.open_track_dialog(self.editor.caret.track);
        }
    }

    fn measure_menu(&mut self, ui: &mut Ui) {
        let m = self.editor.caret.measure;
        if item(ui, "Add measure at end", "") {
            self.editor.append_measure(&mut self.doc);
        }
        if item(ui, "Insert measure before", "") {
            self.doc.edit_song("Insert measure", |s| {
                s.insert_measure(m);
                true
            });
            self.after_edit();
        }
        if item_enabled(ui, self.doc.song.headers.len() > 1, "Remove measure", "") {
            self.doc.edit_song("Remove measure", |s| {
                s.remove_measure(m);
                true
            });
            self.after_edit();
        }
        ui.separator();
        if item(ui, "Clear measure (this track)", "") {
            let t = self.editor.caret.track;
            self.doc.edit_track("Clear measure", t, |s| {
                let h = s.headers[m].clone();
                fill_with_rests(&mut s.tracks[t].measures[m], h.start, h.length());
                true
            });
            self.after_edit();
        }
    }

    fn beat_menu(&mut self, ui: &mut Ui) {
        if item(ui, "Insert rest", "Ins") {
            self.editor.insert_beat(&mut self.doc);
        }
        if item(ui, "Delete note / beat", "Del") {
            self.editor.delete_note(&mut self.doc);
        }
        ui.separator();
        if item(ui, "Chord…", "C") {
            self.open_chord_editor();
            ui.close();
        }
        if item(ui, "Type lyrics", "Y") {
            self.start_lyric_typing();
            ui.close();
        }
        if item(ui, "Text…", "") {
            let text = self.doc.song.beat(self.editor.caret.beat_ref()).and_then(|b| b.text.clone()).unwrap_or_default();
            self.dialog = Some(Dialog::BeatText { text });
        }
    }

    fn player_menu(&mut self, ui: &mut Ui) {
        if item(ui, "Play / pause", "Space") {
            self.toggle_play();
        }
        if item(ui, "Stop", "Esc") {
            self.stop();
        }
        ui.separator();
        let mut met = self.playback.metronome;
        if ui.checkbox(&mut met, "Metronome").changed() {
            self.playback.set_metronome(met);
        }
        ui.checkbox(&mut self.playback.count_in, "Count-in");
        if item(ui, "Loop selection", "Ctrl+L") {
            self.toggle_loop_selection();
        }
        if item_enabled(ui, self.playback.loop_region.is_some(), "Stop looping", "") {
            self.playback.loop_region = None;
        }
        let mut trainer = self.settings.trainer.enabled;
        if ui.checkbox(&mut trainer, "Speed trainer (settings on the toolbar)").changed() {
            self.settings.trainer.enabled = trainer;
            if trainer && self.playback.loop_region.is_none() {
                self.playback.loop_region = Some(self.selection_loop_region());
            }
            self.sync_trainer();
            let song = self.doc.song.clone();
            self.playback.restart_trainer(&song);
        }
        ui.horizontal(|ui| {
            ui.label("Transpose");
            ui.add(egui::DragValue::new(&mut self.playback.transpose).range(-12..=12));
        });
        ui.separator();
        ui.weak("Output");
        let synth_selected = self.settings.midi_port.is_none();
        let sf_name = self.settings.soundfont.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        let sf_label = match &sf_name {
            Some(n) => format!("SoundFont: {n}"),
            None => "SoundFont (none chosen yet)".to_string(),
        };
        if ui.add_enabled(sf_name.is_some(), egui::RadioButton::new(synth_selected, sf_label)).clicked() {
            self.settings.midi_port = None;
            self.reopen_output();
        }
        for port in tg_player::list_ports() {
            let sel = self.settings.midi_port.as_deref() == Some(port.as_str());
            let label =
                if tg_player::is_system_synth(&port) { "Windows synthesizer (no SoundFont)".to_string() } else { format!("MIDI: {port}") };
            if ui.radio(sel, label).on_hover_text(&port).clicked() {
                self.settings.midi_port = Some(port);
                self.reopen_output();
            }
        }
        if item(ui, "Get SoundFonts…", "") {
            self.soundfonts.open();
        }
        if item(ui, "Choose SoundFont…", "") {
            self.files.pick_file(
                crate::file_dialog::Purpose::LoadSoundFont,
                Some("Choose SoundFont"),
                &[crate::file_dialog::Filter { name: "SoundFont", extensions: &["sf2"] }],
                None,
            );
        }
        if ui.add(egui::Slider::new(&mut self.settings.master_volume, 0.0..=1.0).text("Volume")).changed() {
            if self.settings.master_muted && self.settings.master_volume > 0.0 {
                self.settings.master_muted = false;
            }
            self.apply_master_volume();
        }
        if ui.checkbox(&mut self.settings.master_muted, "Mute app").changed() {
            self.apply_master_volume();
        }
        if item(ui, "All notes off (panic)", "") {
            self.playback.player.panic();
        }
        if item(ui, "Amp & tone…", "") {
            self.open_amp_window();
            ui.close();
        }
        ui.separator();
        ui.weak("Input");
        let input_none = self.settings.midi_input.is_none();
        if ui.radio(input_none, "No MIDI input").clicked() {
            self.settings.midi_input = None;
            let _ = self.midi_in.open(None);
        }
        for port in crate::midi_in::MidiIn::ports() {
            let sel = self.settings.midi_input.as_deref() == Some(port.as_str());
            if ui.radio(sel, &port).clicked() {
                self.settings.midi_input = Some(port.clone());
                if let Err(e) = self.midi_in.open(Some(&port)) {
                    self.notify(e, true);
                }
            }
        }
        ui.separator();
        ui.weak("Mapping");
        let as_played = self.settings.input_layout.is_none();
        if ui.radio(as_played, "As played").on_hover_text("A key plays its own pitch. On a drum track it plays that GM drum.").clicked() {
            self.settings.input_layout = None;
            self.mapping = None;
            self.armed = None;
        }
        for kind in crate::midi_map::LayoutKind::ALL {
            let sel = self.settings.input_layout == Some(kind);
            if ui
                .radio(sel, kind.label())
                .on_hover_text("Click any key, fret or pad, or follow the highlight, and tap it on your controller.")
                .clicked()
            {
                self.begin_mapping(kind);
                ui.close();
            }
        }
        if self.settings.input_layout.is_some() && ui.button("Clear map").on_hover_text("Forget every key in the selected layout").clicked()
        {
            self.clear_input_layout();
            ui.close();
        }
    }

    fn view_menu(&mut self, ui: &mut Ui) {
        ui.checkbox(&mut self.score.show_notation, "Standard notation");
        ui.checkbox(&mut self.score.show_tab, "Tablature");
        ui.checkbox(&mut self.score.show_lyrics, "Lyrics");
        ui.checkbox(&mut self.score.chord_diagrams, "Chord diagrams");
        ui.checkbox(&mut self.score.multi_track, "All tracks (multi-track)");
        ui.checkbox(&mut self.score.horizontal, "Horizontal scrolling (one line)")
            .on_hover_text("The whole score on one line: the wheel scrolls sideways and playback follows across");
        if self.score.horizontal {
            // how playback follows on one line
            ui.indent("horizontal_follow", |ui| {
                ui.label(egui::RichText::new("While playing").small());
                for mode in crate::score_view::HorizontalFollow::ALL {
                    ui.radio_value(&mut self.score.horizontal_follow, mode, mode.label());
                }
            });
        }
        ui.separator();
        ui.checkbox(&mut self.settings.show_inspector, "Edit panel");
        ui.checkbox(&mut self.settings.show_fretboard, "Instrument panel (neck / keys / drums)");
        ui.checkbox(&mut self.settings.show_tracks, "Tracks panel");
        ui.checkbox(&mut self.score.follow, "Follow playback");
        ui.horizontal(|ui| {
            ui.label("Zoom");
            ui.add(egui::Slider::new(&mut self.score.zoom, 0.5..=2.5).step_by(0.05));
        });
        ui.separator();
        if ui.checkbox(&mut self.settings.dark, "Dark mode").changed() {
            ui_kit::set_dark(ui.ctx(), self.settings.dark);
        }
    }

    /// Stop using a SoundFont: play through the system synthesizer.
    pub(super) fn use_system_synth(&mut self) {
        match tg_player::system_synth_port() {
            Some(port) => {
                self.settings.midi_port = Some(port);
                self.reopen_output();
                self.notes.info("Now playing through the Windows synthesizer");
            }
            None => self.notes.error("No system synthesizer", "This computer has no built-in MIDI synthesizer to switch to."),
        }
    }

    pub(super) fn reopen_output(&mut self) {
        self.playback.stop();
        let sf = self.settings.soundfont.clone();
        let port = self.settings.midi_port.clone();
        self.playback.open_output(sf, port);
        self.apply_master_volume();
        self.playback.update_tracks(&self.doc.song);
        // audio tracks are decoded at the output's rate
        self.redecode_audio_if_rate_changed();
    }
}
