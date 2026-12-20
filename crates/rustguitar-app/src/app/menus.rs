//! Menu contents. `menus` adds the top-level menu buttons to whatever `Ui`
//! it is given: inline in a wide top bar, or nested inside the ☰ popup when
//! the window is narrow. On macOS the native menu bar (`app/macos_menu.rs`)
//! replaces these buttons; both dispatch through `menu_model::MenuCommand`.

use super::App;
#[cfg(not(target_os = "macos"))]
use super::menu_model::{MenuCommand, shortcut_label};
#[cfg(not(target_os = "macos"))]
use egui::{Button, Ui};

/// A menu entry with a right-aligned shortcut.
#[cfg(not(target_os = "macos"))]
fn item(ui: &mut Ui, label: &str, shortcut: &str) -> bool {
    let sc = shortcut_label(shortcut);
    ui.add(Button::new(label).shortcut_text(sc.as_ref())).clicked()
}

#[cfg(not(target_os = "macos"))]
fn item_enabled(ui: &mut Ui, enabled: bool, label: &str, shortcut: &str) -> bool {
    let sc = shortcut_label(shortcut);
    ui.add_enabled(enabled, Button::new(label).shortcut_text(sc.as_ref())).clicked()
}

impl App {
    #[cfg(not(target_os = "macos"))]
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
                self.execute_menu_command(ui.ctx(), MenuCommand::Tuner);
                ui.close();
            }
            if item(ui, "Chord editor…", "C") {
                self.execute_menu_command(ui.ctx(), MenuCommand::Chord);
                ui.close();
            }
            if item(ui, "Lyrics…", "Shift+Y") {
                self.execute_menu_command(ui.ctx(), MenuCommand::Lyrics);
                ui.close();
            }
        });
        ui.menu_button("View", |ui| self.view_menu(ui));
        ui.menu_button("Help", |ui| {
            if item(ui, "Keyboard shortcuts", "") {
                self.execute_menu_command(ui.ctx(), MenuCommand::Shortcuts);
            }
            ui.separator();
            if item(ui, "Check for updates…", "") {
                self.execute_menu_command(ui.ctx(), MenuCommand::CheckUpdates);
            }
            if item(ui, "Support RustGuitar…", "") {
                self.execute_menu_command(ui.ctx(), MenuCommand::Support);
            }
            ui.separator();
            if item(ui, "About RustGuitar", "") {
                self.execute_menu_command(ui.ctx(), MenuCommand::About);
            }
        });
    }

    #[cfg(not(target_os = "macos"))]
    fn file_menu(&mut self, ui: &mut Ui) {
        if item(ui, "New", "Ctrl+N") {
            self.execute_menu_command(ui.ctx(), MenuCommand::New);
        }
        if item(ui, "Open…", "Ctrl+O") {
            self.execute_menu_command(ui.ctx(), MenuCommand::Open);
        }
        ui.menu_button("Open recent", |ui| {
            let recent = self.settings.recent.clone();
            if recent.is_empty() {
                ui.weak("No recent files");
            }
            for p in recent {
                let name = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string());
                if ui.button(name).on_hover_text(p.display().to_string()).clicked() {
                    self.execute_menu_command(ui.ctx(), MenuCommand::OpenRecent(p));
                }
            }
        });
        ui.separator();
        if item(ui, "Save", "Ctrl+S") {
            self.execute_menu_command(ui.ctx(), MenuCommand::Save);
        }
        if item(ui, "Save as…", "Ctrl+Shift+S") {
            self.execute_menu_command(ui.ctx(), MenuCommand::SaveAs);
        }
        if item(ui, "Import audio track…", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::ImportAudio);
            ui.close();
        }
        if item(ui, "Save project…", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::SaveProject);
            ui.close();
        }
        ui.separator();
        if item(ui, "Print…", "Ctrl+P") {
            self.execute_menu_command(ui.ctx(), MenuCommand::Print);
            ui.close();
        }
        ui.menu_button("Export", |ui| {
            if item(ui, "MIDI (.mid)", "") {
                self.execute_menu_command(ui.ctx(), MenuCommand::ExportMidi);
            }
            if item(ui, "Guitar Pro 7/8 (.gp)", "") {
                self.execute_menu_command(ui.ctx(), MenuCommand::ExportGp);
            }
            if item(ui, "Guitar Pro 5 (.gp5)", "") {
                self.execute_menu_command(ui.ctx(), MenuCommand::ExportGp5);
            }
            if item(ui, "Audio: stems and mix (WAV, FLAC)…", "") {
                self.execute_menu_command(ui.ctx(), MenuCommand::ExportAudio);
                ui.close();
            }
            if item(ui, "MusicXML (.musicxml)", "") {
                self.execute_menu_command(ui.ctx(), MenuCommand::ExportMusicXml);
            }
            if item(ui, "SVG (.svg)…", "") {
                self.execute_menu_command(ui.ctx(), MenuCommand::ExportSvg);
                ui.close();
            }
            if item(ui, "ASCII tablature (.txt)", "") {
                self.execute_menu_command(ui.ctx(), MenuCommand::ExportAscii);
            }
            if item(ui, "LilyPond (.ly)", "") {
                self.execute_menu_command(ui.ctx(), MenuCommand::ExportLilyPond);
            }
            if item(ui, "PDF…", "") {
                self.execute_menu_command(ui.ctx(), MenuCommand::ExportPdf);
            }
        });
        ui.separator();
        if item(ui, "Quit", "Alt+F4") {
            self.execute_menu_command(ui.ctx(), MenuCommand::Quit);
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn edit_menu(&mut self, ui: &mut Ui) {
        let undo = self.doc.undo_label().map(|l| format!("Undo {l}")).unwrap_or_else(|| "Undo".into());
        if item_enabled(ui, self.doc.can_undo(), &undo, "Ctrl+Z") {
            self.execute_menu_command(ui.ctx(), MenuCommand::Undo);
        }
        let redo = self.doc.redo_label().map(|l| format!("Redo {l}")).unwrap_or_else(|| "Redo".into());
        if item_enabled(ui, self.doc.can_redo(), &redo, "Ctrl+Y") {
            self.execute_menu_command(ui.ctx(), MenuCommand::Redo);
        }
        ui.separator();
        let selected = self.editor.span(&self.doc.song).is_some();
        if item_enabled(ui, selected, "Cut", "Ctrl+X") {
            self.execute_menu_command(ui.ctx(), MenuCommand::Cut);
        }
        if item_enabled(ui, selected, "Copy", "Ctrl+C") {
            self.execute_menu_command(ui.ctx(), MenuCommand::Copy);
        }
        let paste = self.editor.clipboard_summary().map(|s| format!("Paste {s}")).unwrap_or_else(|| "Paste".into());
        if item_enabled(ui, self.editor.clipboard.is_some(), &paste, "Ctrl+V") {
            self.execute_menu_command(ui.ctx(), MenuCommand::Paste);
        }
        if item_enabled(ui, self.editor.clipboard.is_some(), "Paste special…", "Ctrl+Shift+V") {
            self.execute_menu_command(ui.ctx(), MenuCommand::PasteSpecial);
        }
        if item_enabled(ui, selected, "Delete selection", "Del") {
            self.execute_menu_command(ui.ctx(), MenuCommand::DeleteSelection);
        }
        if item(ui, "Select all measures", "Ctrl+A") {
            self.execute_menu_command(ui.ctx(), MenuCommand::SelectAllMeasures);
        }
        ui.weak(format!("Shift+arrows select beats,\n{} arrows whole measures", shortcut_label("Ctrl+Shift+")));
        ui.separator();
        if ui.radio(self.editor.caret.voice == 0, "Voice 1").clicked() {
            self.execute_menu_command(ui.ctx(), MenuCommand::SetVoice(0));
        }
        if ui.radio(self.editor.caret.voice == 1, "Voice 2").clicked() {
            self.execute_menu_command(ui.ctx(), MenuCommand::SetVoice(1));
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn song_menu(&mut self, ui: &mut Ui) {
        let m = self.editor.caret.measure;
        if item(ui, "Song properties…", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::SongProperties);
        }
        ui.separator();
        if item(ui, "Tempo…", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::Tempo);
        }
        if item(ui, "Time signature…", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::TimeSignature);
        }
        if item(ui, "Key signature / clef…", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::KeySignature);
        }
        if item(ui, "Repeats / endings…", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::Repeats);
        }
        if item(ui, "Marker…", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::Marker);
        }
        let mut lb = self.doc.song.headers[m].line_break;
        if ui.checkbox(&mut lb, "Line break after this measure").changed() {
            self.execute_menu_command(ui.ctx(), MenuCommand::ToggleLineBreak);
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn track_menu(&mut self, ui: &mut Ui) {
        if item(ui, "Add track", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::AddTrack);
        }
        if item_enabled(ui, self.doc.song.tracks.len() > 1, "Remove track", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::RemoveTrack);
        }
        ui.separator();
        if item(ui, "Lyrics…", "Shift+Y") {
            self.execute_menu_command(ui.ctx(), MenuCommand::Lyrics);
            ui.close();
        }
        if item(ui, "Amp & tone…", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::AmpAndTone);
            ui.close();
        }
        if item(ui, "Properties / tuning…", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::TrackProperties);
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn measure_menu(&mut self, ui: &mut Ui) {
        if item(ui, "Add measure at end", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::AddMeasureEnd);
        }
        if item(ui, "Insert measure before", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::InsertMeasureBefore);
        }
        if item_enabled(ui, self.doc.song.headers.len() > 1, "Remove measure", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::RemoveMeasure);
        }
        ui.separator();
        if item(ui, "Clear measure (this track)", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::ClearMeasure);
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn beat_menu(&mut self, ui: &mut Ui) {
        if item(ui, "Insert rest", "Ins") {
            self.execute_menu_command(ui.ctx(), MenuCommand::InsertRest);
        }
        if item(ui, "Delete note / beat", "Del") {
            self.execute_menu_command(ui.ctx(), MenuCommand::DeleteNote);
        }
        ui.separator();
        if item(ui, "Chord…", "C") {
            self.execute_menu_command(ui.ctx(), MenuCommand::Chord);
            ui.close();
        }
        if item(ui, "Type lyrics", "Y") {
            self.execute_menu_command(ui.ctx(), MenuCommand::TypeLyrics);
            ui.close();
        }
        if item(ui, "Text…", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::BeatText);
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn player_menu(&mut self, ui: &mut Ui) {
        if item(ui, "Play / pause", "Space") {
            self.execute_menu_command(ui.ctx(), MenuCommand::PlayPause);
        }
        if item(ui, "Stop", "Esc") {
            self.execute_menu_command(ui.ctx(), MenuCommand::Stop);
        }
        ui.separator();
        let mut met = self.playback.metronome;
        if ui.checkbox(&mut met, "Metronome").changed() {
            self.execute_menu_command(ui.ctx(), MenuCommand::ToggleMetronome);
        }
        let mut count_in = self.playback.count_in;
        if ui.checkbox(&mut count_in, "Count-in").changed() {
            self.execute_menu_command(ui.ctx(), MenuCommand::ToggleCountIn);
        }
        if item(ui, "Loop selection", "Ctrl+L") {
            self.execute_menu_command(ui.ctx(), MenuCommand::LoopSelection);
        }
        if item_enabled(ui, self.playback.loop_region.is_some(), "Stop looping", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::StopLooping);
        }
        let mut trainer = self.settings.trainer.enabled;
        if ui.checkbox(&mut trainer, "Speed trainer (settings on the toolbar)").changed() {
            self.execute_menu_command(ui.ctx(), MenuCommand::ToggleSpeedTrainer);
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
            self.execute_menu_command(ui.ctx(), MenuCommand::SelectSynthOutput);
        }
        for port in tg_player::list_ports() {
            let sel = self.settings.midi_port.as_deref() == Some(port.as_str());
            let label =
                if tg_player::is_system_synth(&port) { "Windows synthesizer (no SoundFont)".to_string() } else { format!("MIDI: {port}") };
            if ui.radio(sel, label).on_hover_text(&port).clicked() {
                self.execute_menu_command(ui.ctx(), MenuCommand::SelectMidiOutput(port));
            }
        }
        if item(ui, "Get SoundFonts…", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::GetSoundFonts);
        }
        if item(ui, "Choose SoundFont…", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::ChooseSoundFont);
        }
        if ui.add(egui::Slider::new(&mut self.settings.master_volume, 0.0..=1.0).text("Volume")).changed() {
            if self.settings.master_muted && self.settings.master_volume > 0.0 {
                self.settings.master_muted = false;
            }
            self.apply_master_volume();
        }
        let mut muted = self.settings.master_muted;
        if ui.checkbox(&mut muted, "Mute app").changed() {
            self.execute_menu_command(ui.ctx(), MenuCommand::ToggleMasterMute);
        }
        if item(ui, "All notes off (panic)", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::AllNotesOff);
        }
        if item(ui, "Amp & tone…", "") {
            self.execute_menu_command(ui.ctx(), MenuCommand::AmpAndTone);
            ui.close();
        }
        ui.separator();
        ui.weak("Input");
        let input_none = self.settings.midi_input.is_none();
        if ui.radio(input_none, "No MIDI input").clicked() {
            self.execute_menu_command(ui.ctx(), MenuCommand::SelectNoMidiInput);
        }
        for port in crate::midi_in::MidiIn::ports() {
            let sel = self.settings.midi_input.as_deref() == Some(port.as_str());
            if ui.radio(sel, &port).clicked() {
                self.execute_menu_command(ui.ctx(), MenuCommand::SelectMidiInput(port));
            }
        }
        ui.separator();
        ui.weak("Mapping");
        let as_played = self.settings.input_layout.is_none();
        if ui.radio(as_played, "As played").on_hover_text("A key plays its own pitch. On a drum track it plays that GM drum.").clicked() {
            self.execute_menu_command(ui.ctx(), MenuCommand::MappingAsPlayed);
        }
        for kind in crate::midi_map::LayoutKind::ALL {
            let sel = self.settings.input_layout == Some(kind);
            if ui
                .radio(sel, kind.label())
                .on_hover_text("Click any key, fret or pad, or follow the highlight, and tap it on your controller.")
                .clicked()
            {
                self.execute_menu_command(ui.ctx(), MenuCommand::BeginMapping(kind));
                ui.close();
            }
        }
        if self.settings.input_layout.is_some() && ui.button("Clear map").on_hover_text("Forget every key in the selected layout").clicked()
        {
            self.execute_menu_command(ui.ctx(), MenuCommand::ClearInputLayout);
            ui.close();
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn view_menu(&mut self, ui: &mut Ui) {
        let mut notation = self.score.show_notation;
        if ui.checkbox(&mut notation, "Standard notation").changed() {
            self.execute_menu_command(ui.ctx(), MenuCommand::ToggleNotation);
        }
        let mut tab = self.score.show_tab;
        if ui.checkbox(&mut tab, "Tablature").changed() {
            self.execute_menu_command(ui.ctx(), MenuCommand::ToggleTab);
        }
        let mut lyrics = self.score.show_lyrics;
        if ui.checkbox(&mut lyrics, "Lyrics").changed() {
            self.execute_menu_command(ui.ctx(), MenuCommand::ToggleLyrics);
        }
        let mut chords = self.score.chord_diagrams;
        if ui.checkbox(&mut chords, "Chord diagrams").changed() {
            self.execute_menu_command(ui.ctx(), MenuCommand::ToggleChordDiagrams);
        }
        let mut multi = self.score.multi_track;
        if ui.checkbox(&mut multi, "All tracks (multi-track)").changed() {
            self.execute_menu_command(ui.ctx(), MenuCommand::ToggleMultiTrack);
        }
        let mut horizontal = self.score.horizontal;
        if ui
            .checkbox(&mut horizontal, "Horizontal scrolling (one line)")
            .on_hover_text("The whole score on one line: the wheel scrolls sideways and playback follows across")
            .changed()
        {
            self.execute_menu_command(ui.ctx(), MenuCommand::ToggleHorizontal);
        }
        if self.score.horizontal {
            // how playback follows on one line
            ui.indent("horizontal_follow", |ui| {
                ui.label(egui::RichText::new("While playing").small());
                for mode in crate::score_view::HorizontalFollow::ALL {
                    if ui.radio(self.score.horizontal_follow == mode, mode.label()).clicked() {
                        self.execute_menu_command(ui.ctx(), MenuCommand::SetHorizontalFollow(mode));
                    }
                }
            });
        }
        ui.separator();
        let mut inspector = self.settings.show_inspector;
        if ui.checkbox(&mut inspector, "Edit panel").changed() {
            self.execute_menu_command(ui.ctx(), MenuCommand::ToggleInspector);
        }
        let mut fretboard = self.settings.show_fretboard;
        if ui.checkbox(&mut fretboard, "Instrument panel (neck / keys / drums)").changed() {
            self.execute_menu_command(ui.ctx(), MenuCommand::ToggleFretboard);
        }
        let mut tracks = self.settings.show_tracks;
        if ui.checkbox(&mut tracks, "Tracks panel").changed() {
            self.execute_menu_command(ui.ctx(), MenuCommand::ToggleTracks);
        }
        let mut follow = self.score.follow;
        if ui.checkbox(&mut follow, "Follow playback").changed() {
            self.execute_menu_command(ui.ctx(), MenuCommand::ToggleFollowPlayback);
        }
        ui.horizontal(|ui| {
            ui.label("Zoom");
            ui.add(egui::Slider::new(&mut self.score.zoom, 0.5..=2.5).step_by(0.05));
        });
        ui.separator();
        let mut dark = self.settings.dark;
        if ui.checkbox(&mut dark, "Dark mode").changed() {
            self.execute_menu_command(ui.ctx(), MenuCommand::ToggleDark);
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
