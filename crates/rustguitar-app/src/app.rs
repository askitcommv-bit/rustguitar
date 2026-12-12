//! Top-level application: files, keyboard, panels and the frame layout.
//! The window chrome (top bar, status bar) is in `app/chrome.rs`, the menu
//! contents in `app/menus.rs`.

mod amp;
mod audio_export;
mod audio_tracks;
mod chords;
mod chrome;
mod font_tip;
mod lyrics;
mod mapping;
mod menus;
mod practice;
mod print;
mod sound_offer;
mod tuner;

pub use audio_export::AudioExportPrefs;
pub use audio_tracks::SongAudio;
pub use tuner::TunerPrefs;

use crate::dialogs::{self, Dialog, DialogResult};
use crate::document::Document;
use crate::editor::{Editor, Toggle};
use crate::instrument_view::ViewKind;
use crate::midi_in;
use crate::midi_map::{LayoutItem, LayoutKind};
use crate::notifications::Notifications;
use crate::panels::{self, PanelAction};
use crate::playback::Playback;
use crate::score_view::{ScoreAction, ScoreFrame, ScoreView};
use crate::services::Services;
use crate::settings::Settings;
use crate::soundfont_window::{self, SoundFontWindow};
use crate::ui_kit::{self, Tokens};
use egui::{Key, KeyboardShortcut, Modifiers, RichText, vec2};
use std::path::{Path, PathBuf};
use tg_model::drums;
use tg_model::*;
use tg_player::Status;

/// Notes the next Up/Down or staff drag will move.
fn moving_notes(song: &Song, editor: &crate::editor::Editor) -> Vec<tg_render::MovingNote> {
    let held = crate::pitch::active_targets(song, editor.caret.beat_ref(), editor.caret.voice, editor.note_focus, editor.span(song));
    held.into_iter()
        .map(|h| tg_render::MovingNote { track: h.at.track, measure: h.at.measure, beat: h.at.beat, voice: h.voice, string: h.string })
        .collect()
}

/// Where a staff drag started.
struct Grabbed {
    track: usize,
    measure: usize,
    beat: usize,
    voice: usize,
    string: Option<u8>,
    step: i32,
    selection: bool,
}

/// Notes being dragged on the staff. The song is tweaked on each move and
/// folded into one undo step when the pointer is released.
struct PitchDrag {
    before: Song,
    dirty: bool,
    held: Vec<crate::pitch::Held>,
    snaps: Vec<crate::pitch::VoiceSnap>,
    origin: i32,
    /// The grabbed note follows the pointer. A chord or a selection moves
    /// by the distance from `origin`.
    follow: bool,
    track: usize,
}

/// The last MIDI note, drawn on the neck or keyboard even when it did not
/// land in the beat (no string could play it) or the key was off screen.
struct MidiHold {
    track: usize,
    fret: Option<(u8, u8)>,
    pitch: Option<i32>,
    drum: Option<u8>,
}

/// What to do after the user confirmed discarding unsaved changes.
enum AfterDiscard {
    New,
    Open(Option<PathBuf>),
    Quit,
}

/// The tuning question opened this frame, so the Enter that submitted the
/// track dialog must not also answer it.
struct TuningAsk {
    index: usize,
    just_opened: bool,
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
    notes: Notifications,
    /// Updates and support (`services/`).
    services: Services,
    /// Player → Get SoundFonts… (`soundfont_window/`).
    soundfonts: SoundFontWindow,
    chrome: chrome::ChromeState,
    /// Notes of the measure shown on the fretboard (cached per edit).
    fret_measure: crate::fret_notes::MeasureNotes,
    /// Neck or keys per track, and the keyboard's key range (cached per edit).
    view_choice: crate::instrument_view::ViewChoice,
    key_range: crate::instrument_view::KeyRange,
    last_title: String,
    /// Smoothed CPU time of one UI pass (shown in the status bar).
    ui_ms: f32,
    /// The selection last seen by the loop (see `App::loop_follows_selection`).
    loop_seen_span: Option<tg_model::Span>,
    /// The song (and whether it had unsaved changes) when the track dialog
    /// opened, or when OK last committed; its edits apply live.
    track_edit_before: Option<(Song, bool)>,
    /// Waiting for transpose / keep-frets after OK on a changed tuning.
    tuning_ask: Option<TuningAsk>,
    /// In-score lyric field (Y) and the Lyrics panel (Shift+Y), `app/lyrics.rs`.
    lyric_typing: Option<lyrics::LyricTyping>,
    lyrics_panel: lyrics::LyricsPanel,
    /// Audio tracks (backing tracks, recordings), `app/audio_tracks.rs`.
    audio: audio_tracks::AudioTracksState,
    /// File > Export > Audio, `app/audio_export.rs`.
    audio_export: audio_export::AudioExportWindow,
    /// Per-track guitar/bass amp & cab tone (`app/amp.rs`).
    amp: amp::AmpState,
    /// Tools > Tuner (Ctrl+T), `app/tuner.rs`.
    tuner: tuner::TunerWindow,
    /// The chord editor (C), `app/chords.rs`.
    chord_editor: Option<chords::ChordEditor>,
    /// MIDI keyboard / drum kit (`midi_in.rs`). Note-on messages are drained
    /// once a frame.
    midi_in: midi_in::MidiIn,
    /// The layout currently being mapped. The instrument panel shows it.
    mapping: Option<LayoutKind>,
    /// The item the highlight is on.
    armed: Option<LayoutItem>,
    /// The highlight was chosen by a click, so the next note replaces it.
    /// Otherwise a note that is already mapped plays.
    arm_from_click: bool,
    /// Last note from the MIDI controller, lit on the instrument panel.
    midi_hold: Option<MidiHold>,
    /// Notes being dragged on the staff. Tweaked live, one undo on release.
    pitch_drag: Option<PitchDrag>,
    /// File > Print: preview, PDF export and printing.
    print: crate::print_window::PrintWindow,
    /// First launch with nothing that can play: offer to download a SoundFont.
    sound_offer: bool,
    /// A print job running in the background, reporting pages printed.
    printing: Option<std::sync::mpsc::Receiver<Result<usize, String>>>,
    /// Cross-platform open/save file dialogs (rfd on desktop, Android SAF on Android).
    files: crate::file_dialog::FileDialogs,
    /// Developer screenshots (cargo feature `snapshot`).
    #[cfg(feature = "snapshot")]
    snapshot: Option<crate::snapshot::Snapshot>,
}

const SETTINGS_KEY: &str = "rustguitar.settings";

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>) -> Self {
        let music_font = crate::fonts::install(&cc.egui_ctx);
        let mut settings: Settings = cc.storage.and_then(|s| eframe::get_value(s, SETTINGS_KEY)).unwrap_or_default();
        if settings.soundfont.as_ref().is_none_or(|p| !p.exists()) {
            settings.soundfont = Settings::find_soundfont();
        }
        ui_kit::install(&cc.egui_ctx);
        ui_kit::set_dark(&cc.egui_ctx, settings.dark);

        let mut score = ScoreView::new(music_font);
        score.zoom = settings.zoom;
        score.show_notation = settings.show_notation;
        score.show_tab = settings.show_tab;
        score.show_lyrics = settings.show_lyrics;
        score.chord_diagrams = settings.chord_diagrams;
        score.horizontal = settings.horizontal;
        score.horizontal_follow = settings.horizontal_follow;
        score.multi_track = settings.multi_track;
        score.follow = settings.follow;

        // Show the window first; the audio device and SoundFont come up
        // behind it (the SoundFont parses on its own thread).
        let mut playback = Playback::new();
        playback.metronome = settings.metronome;
        playback.metronome_volume = settings.metronome_volume;
        playback.count_in = settings.count_in;
        playback.open_output(settings.soundfont.clone(), settings.midi_port.clone());
        let sound_offer = !settings.sound_offer_seen
            && settings.soundfont.is_none()
            && settings.midi_port.is_none()
            && tg_player::system_synth_port().is_none();
        playback.player.set_master_volume(if settings.master_muted { 0.0 } else { settings.master_volume });

        if settings.layout_maps.drums.is_empty() {
            settings.layout_maps.drums = std::mem::take(&mut settings.drum_map);
        }

        let mut midi_in = midi_in::MidiIn::new();
        if let Some(name) = settings.midi_input.clone()
            && let Err(e) = midi_in.open(Some(&name))
        {
            log::warn!("MIDI input '{name}': {e}");
        }

        let mut app = App {
            doc: Document::new(Song::new_default(), None),
            editor: Editor::default(),
            playback,
            score,
            settings,
            dialog: None,
            confirm: None,
            allow_close: false,
            notes: Notifications::default(),
            services: Services::new(&cc.egui_ctx),
            soundfonts: SoundFontWindow::new(
                Settings::user_soundfont_dir(),
                Settings::soundfont_dirs(),
                Settings::downloads_dir(),
                crate::product::user_agent(),
                &cc.egui_ctx,
            ),
            chrome: chrome::ChromeState::default(),
            fret_measure: Default::default(),
            view_choice: Default::default(),
            key_range: Default::default(),
            last_title: String::new(),
            ui_ms: 0.0,
            loop_seen_span: None,
            track_edit_before: None,
            tuning_ask: None,
            lyric_typing: None,
            lyrics_panel: Default::default(),
            print: Default::default(),
            sound_offer,
            printing: None,
            chord_editor: None,
            midi_in,
            mapping: None,
            armed: None,
            arm_from_click: false,
            midi_hold: None,
            pitch_drag: None,
            tuner: Default::default(),
            audio_export: Default::default(),
            amp: Default::default(),
            audio: Default::default(),
            files: crate::file_dialog::FileDialogs::new(),
            #[cfg(feature = "snapshot")]
            snapshot: crate::snapshot::Snapshot::from_env(),
        };
        if let Some(p) = open {
            app.open_path(&p);
        }
        app
    }

    /// Info goes to a toast; an error opens a modal with a generic title
    /// (prefer `fail` when there is a clear title).
    fn notify(&mut self, text: impl Into<String>, error: bool) {
        if error {
            self.notes.error("Something went wrong", text);
        } else {
            self.notes.info(text);
        }
    }

    /// Results of the SoundFont window: switch the synth, pause for a preview, messages.
    fn apply_soundfont_actions(&mut self, actions: Vec<soundfont_window::Action>) {
        for a in actions {
            match a {
                soundfont_window::Action::Use(path) => {
                    if self.sound_offer {
                        self.sound_offer = false;
                        self.settings.sound_offer_seen = true;
                    }
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.settings.soundfont = Some(path);
                    self.settings.midi_port = None;
                    self.reopen_output();
                    self.notes.info(format!("Now playing with {name}"));
                }
                soundfont_window::Action::UseSystemSynth => self.use_system_synth(),
                soundfont_window::Action::StopPlayback => self.playback.pause(),
                soundfont_window::Action::PickImportFile => {
                    self.files.pick_file(
                        crate::file_dialog::Purpose::ImportSoundFont,
                        Some("Import SoundFont"),
                        &[crate::file_dialog::Filter { name: "SoundFont", extensions: &["sf2"] }],
                        None,
                    );
                }
                soundfont_window::Action::Info(text) => self.notes.info(text),
                soundfont_window::Action::Error { title, detail } => self.notes.error(title, detail),
            }
        }
    }

    /// Show an error the user must acknowledge.
    fn fail(&mut self, title: &str, detail: impl Into<String>) {
        self.notes.error(title, detail);
    }

    // ---------------------------------------------------------------- files

    fn load_song(&mut self, song: Song, path: Option<PathBuf>) {
        self.playback.stop();
        self.amp.reset(song.tracks.len());
        self.playback.player.set_channel_amps(Vec::new());
        self.doc = Document::new(song, path);
        self.editor = Editor::default();
        self.editor.caret.clamp(&self.doc.song);
        self.editor.sync_duration(&self.doc.song);
        self.playback.update_tracks(&self.doc.song);
        self.view_choice.clear();
        self.score.hidden.clear();
    }

    fn open_path(&mut self, path: &Path) {
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(audio_tracks::PROJECT_EXTENSION)) {
            self.open_project(path);
            return;
        }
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
                self.restore_audio();
                self.settings.add_recent(path);
                self.notify(summary, false);
            }
            Err(e) => self.fail("Couldn't open the file", format!("{}\n\n{e}", path.display())),
        }
    }

    fn open_dialog(&mut self) {
        let exts = [tg_io::OPEN_EXTENSIONS, &[audio_tracks::PROJECT_EXTENSION]].concat();
        let dir = self.settings.last_dir.clone();
        self.files.pick_file(
            crate::file_dialog::Purpose::OpenSong,
            Some("Open song or project"),
            &[
                crate::file_dialog::Filter { name: "Songs and projects", extensions: &exts },
                crate::file_dialog::Filter { name: "All files", extensions: &["*"] },
            ],
            dir.as_deref(),
        );
    }

    fn save(&mut self, save_as: bool) -> bool {
        self.save_with_after(save_as, None)
    }

    fn save_with_after(&mut self, save_as: bool, after_discard: Option<AfterDiscard>) -> bool {
        let direct_path = match (&self.doc.path, save_as) {
            (Some(p), false)
                if tg_io::SaveFormat::from_path(p).is_some()
                    && !is_export_only(p)
                    && !crate::file_dialog::FileDialogs::is_ephemeral_cache_path(p) =>
            {
                Some(p.clone())
            }
            _ => None,
        };
        if let Some(path) = direct_path {
            let ok = self.write_song_to(path, crate::file_dialog::SaveTarget::default());
            if ok && let Some(then) = after_discard {
                self.after_discard(then);
            }
            return ok;
        }
        let stem = self
            .doc
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| if self.doc.song.info.name.is_empty() { "untitled".into() } else { self.doc.song.info.name.clone() });
        let dir = self.settings.last_dir.clone();
        let after = after_discard.map(after_discard_to_action);
        self.files.save_file(
            crate::file_dialog::Purpose::SaveSong { after_discard: after },
            &format!("{stem}.tg"),
            &[
                crate::file_dialog::Filter { name: "TuxGuitar", extensions: &["tg"] },
                crate::file_dialog::Filter { name: "Guitar Pro 7/8", extensions: &["gp"] },
                crate::file_dialog::Filter { name: "Guitar Pro 5", extensions: &["gp5"] },
                crate::file_dialog::Filter { name: "MIDI", extensions: &["mid"] },
            ],
            dir.as_deref(),
        );
        // On desktop the dialog already completed synchronously; drain now so callers
        // (such as confirm_discard) see immediate completion.
        self.poll_file_dialogs();
        false
    }

    fn write_song_to(&mut self, path: PathBuf, target: crate::file_dialog::SaveTarget) -> bool {
        match tg_io::save(&self.doc.song, &path) {
            Ok(()) => {
                let msg = if is_export_only(&path) {
                    format!("Exported {}", path.display())
                } else {
                    self.settings.add_recent(&path);
                    self.doc.mark_saved(path.clone());
                    format!("Saved {}", path.display())
                };
                if !self.files.commit_save(&path, target, msg.clone()) {
                    self.notify(msg, false);
                }
                true
            }
            Err(e) => {
                self.fail("Couldn't save", format!("{}\n\n{e}", path.display()));
                false
            }
        }
    }

    fn export(&mut self, ext: &str, name: &str) {
        let stem =
            self.doc.path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "song".into());
        self.files.save_file(
            crate::file_dialog::Purpose::ExportSong,
            &format!("{stem}.{ext}"),
            &[crate::file_dialog::Filter { name, extensions: &[ext] }],
            None,
        );
    }

    fn poll_file_dialogs(&mut self) {
        use crate::file_dialog::{Outcome, Purpose};
        for answer in self.files.poll() {
            match answer.outcome {
                Outcome::Cancelled => {}
                Outcome::Failed(e) => self.fail("File dialog failed", e),
                Outcome::Picked(paths) => match answer.purpose {
                    Purpose::OpenSong => {
                        if let Some(p) = paths.into_iter().next() {
                            self.open_path(&p);
                        }
                    }
                    Purpose::LoadSoundFont => {
                        if let Some(p) = paths.into_iter().next() {
                            self.settings.soundfont = Some(p);
                            self.settings.midi_port = None;
                            self.reopen_output();
                        }
                    }
                    Purpose::ImportSoundFont => {
                        if let Some(p) = paths.into_iter().next() {
                            self.soundfonts.import_from(p);
                        }
                    }
                    Purpose::LoadCabIr { track } => {
                        if let Some(p) = paths.into_iter().next() {
                            self.finish_load_cab_ir(track, p);
                        }
                    }
                    Purpose::ImportAudio => self.import_audio(paths),
                    Purpose::PickFfmpeg => {
                        if let Some(p) = paths.into_iter().next() {
                            self.finish_pick_ffmpeg(p);
                        }
                    }
                    _ => {}
                },
                Outcome::SaveTo { path, target } => match answer.purpose {
                    Purpose::SaveSong { after_discard } => {
                        if self.write_song_to(path, target)
                            && let Some(then) = after_discard
                        {
                            self.after_discard(action_to_after_discard(then));
                        }
                    }
                    Purpose::ExportSong => match tg_io::save(&self.doc.song, &path) {
                        Ok(()) => {
                            let msg = format!("Exported {}", path.display());
                            if !self.files.commit_save(&path, target, msg.clone()) {
                                self.notify(msg, false);
                            }
                        }
                        Err(e) => self.fail("Export failed", format!("{}\n\n{e}", path.display())),
                    },
                    Purpose::ExportPdf => self.finish_export_pdf(path, target),
                    Purpose::ExportSvg => self.finish_export_svg(path, target),
                    Purpose::SaveProject { song_path } => self.finish_save_project(song_path, path, target),
                    _ => {}
                },
                Outcome::Folder(folder) => {
                    if matches!(answer.purpose, Purpose::PickExportFolder) {
                        self.settings.audio_export.folder = Some(folder);
                    }
                }
            }
        }
        for commit in self.files.poll_save_commits() {
            match commit {
                Ok(msg) => self.notify(msg, false),
                Err(e) => self.fail("Could not write to chosen file", e),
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
            AfterDiscard::New => {
                self.load_song(Song::new_default(), None);
                self.restore_audio();
            }
            AfterDiscard::Open(Some(p)) => self.open_path(&p),
            AfterDiscard::Open(None) => self.open_dialog(),
            AfterDiscard::Quit => self.allow_close = true,
        }
    }

    /// The "save your changes?" modal shown before `then` would discard edits.
    fn confirm_discard(&mut self, ctx: &egui::Context, then: AfterDiscard, t: Tokens) {
        enum Choice {
            Save,
            Discard,
            Cancel,
        }
        let mut choice = None;
        let name = self.doc.title().trim_end_matches(" *").to_string();
        let modal = egui::Modal::new(egui::Id::unique("unsaved_changes")).show(ctx, |ui| {
            ui.set_width(400.0_f32.min(ctx.content_rect().width() - 32.0).max(240.0));
            ui.label(RichText::new("Save your changes?").size(16.0).strong().color(t.text));
            ui.add_space(4.0);
            ui.label(RichText::new(format!("“{name}” has changes that aren't saved yet.")).color(t.text_muted));
            ui.add_space(14.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let size = vec2(84.0, 28.0);
                let save = egui::Button::new(RichText::new("Save").color(egui::Color32::WHITE)).fill(t.accent).min_size(size);
                if ui.add(save).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                    choice = Some(Choice::Save);
                }
                if ui.add(egui::Button::new("Don't save").min_size(size)).clicked() {
                    choice = Some(Choice::Discard);
                }
                if ui.add(egui::Button::new("Cancel").min_size(size)).clicked() {
                    choice = Some(Choice::Cancel);
                }
            });
        });
        if choice.is_none() && modal.should_close() {
            choice = Some(Choice::Cancel);
        }
        match choice {
            None => self.confirm = Some(then),
            Some(Choice::Cancel) => {}
            Some(Choice::Save) => {
                self.save_with_after(false, Some(then));
            }
            Some(Choice::Discard) => {
                self.doc.dirty = false;
                self.after_discard(then);
            }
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
        // the view follows the playhead back to where playback starts
        self.score.reveal_caret();
    }

    pub(super) fn apply_master_volume(&mut self) {
        let vol = if self.settings.master_muted { 0.0 } else { self.settings.master_volume };
        self.playback.player.set_master_volume(vol);
    }

    pub(super) fn set_song_tempo(&mut self, measure: usize, bpm: f32, to_end: bool) {
        if measure >= self.doc.song.headers.len() {
            return;
        }
        let target = Tempo::quarter(bpm);
        if self.doc.song.headers[measure].tempo == target && !to_end {
            return;
        }
        self.doc.edit_song("Tempo", |s| {
            let old = s.headers[measure].tempo;
            for i in measure..s.headers.len() {
                if i > measure && (!to_end || s.headers[i].tempo != old) {
                    break;
                }
                s.headers[i].tempo = target;
            }
            true
        });
    }

    // -------------------------------------------------------------- editing

    fn after_edit(&mut self) {
        self.editor.selection = None;
        self.editor.caret.clamp(&self.doc.song);
    }

    // ------------------------------------------------------------ clipboard

    /// Copy/cut to both the in-app clipboard and the system clipboard so
    /// clips can be pasted across separate RustGuitar windows and songs.
    fn copy(&mut self, ctx: &egui::Context, cut: bool) {
        let ok = if cut { self.editor.cut(&mut self.doc) } else { self.editor.copy(&self.doc.song) };
        match self.editor.clipboard_summary().filter(|_| ok) {
            Some(s) => {
                if let Some(clip) = &self.editor.clipboard {
                    ctx.copy_text(clip.encode_text());
                }
                self.notify(format!("{} {s}", if cut { "Cut" } else { "Copied" }), false);
            }
            None => self.notify("Select beats (Shift+arrows) or measures (Ctrl+Shift+arrows) first", false),
        }
    }

    fn paste(&mut self) {
        self.paste_with(PasteOptions::default());
    }

    fn paste_with(&mut self, opts: PasteOptions) {
        if self.editor.paste_with(&mut self.doc, opts) {
            self.after_edit();
        } else {
            self.notify("Nothing to paste", false);
        }
    }

    fn preview(&mut self, e: Option<crate::editor::Entered>) {
        if let Some(e) = e {
            self.playback.preview(&self.doc.song, e.track, e.string, e.fret);
        }
    }

    /// Start moving the notes under the pointer. A selection that covers
    /// more than this beat moves as a whole; otherwise one notehead, or
    /// every note of the beat.
    fn begin_pitch_drag(&mut self, g: Grabbed) {
        if self.pitch_drag.is_some() {
            self.finish_pitch(None);
        }
        let song = self.doc.song.clone();
        let at = BeatRef { track: g.track, measure: g.measure, beat: g.beat };
        let held = if g.selection {
            match self.editor.span(&song) {
                Some(span) => crate::pitch::hold_span(&song, g.track, span),
                None => return,
            }
        } else if let Some(string) = g.string {
            crate::pitch::hold_one(&song, at, g.voice, string).into_iter().collect()
        } else {
            crate::pitch::hold_beat(&song, at, g.voice)
        };
        if held.is_empty() {
            return;
        }
        let snaps = crate::pitch::snaps(&song, &held);
        let before = (*song).clone();
        let dirty = self.doc.dirty;
        if !g.selection {
            self.editor.goto(&song, g.track, g.measure, g.beat);
            self.editor.caret.voice = g.voice.min(1);
            if let Some(s) = g.string {
                self.editor.caret.string = s;
                self.editor.note_focus = Some(s);
            }
        }
        self.pitch_drag =
            Some(PitchDrag { before, dirty, held, snaps, origin: g.step, follow: g.string.is_some() && !g.selection, track: g.track });
    }

    fn nudge_pitch(&mut self, step: i32) {
        let Some(drag) = self.pitch_drag.as_ref() else { return };
        let snaps = drag.snaps.clone();
        let moves = crate::pitch::placements(&drag.held, drag.origin, step, drag.follow);
        let follow = drag.follow;
        let track = drag.track;
        let dirty = drag.dirty;
        let mut landed = Vec::new();
        self.doc.tweak(|song| {
            crate::pitch::restore(song, &snaps);
            landed = song.place_pitches(&moves);
        });
        let unchanged = self.pitch_drag.as_ref().is_some_and(|d| *self.doc.song == d.before);
        if unchanged {
            self.doc.dirty = dirty;
        }
        let Some((string, fret)) = landed.into_iter().flatten().next() else {
            // Back where the drag started, or the note could not move: the
            // caret stays on the string the note still occupies.
            if follow
                && self.editor.selection.is_none()
                && let Some(string) = self.pitch_drag.as_ref().and_then(|d| d.held.first()).map(|h| h.string)
            {
                self.editor.note_focus = Some(string);
                self.editor.caret.string = string;
            }
            return;
        };
        if follow && self.editor.selection.is_none() {
            self.editor.note_focus = Some(string);
            self.editor.caret.string = string;
        }
        self.preview(Some(crate::editor::Entered { track, string, fret }));
    }

    fn finish_pitch(&mut self, step: Option<i32>) {
        if self.pitch_drag.is_none() {
            return;
        }
        if let Some(step) = step {
            self.nudge_pitch(step);
        }
        let Some(drag) = self.pitch_drag.take() else { return };
        if *self.doc.song == drag.before {
            self.doc.dirty = drag.dirty;
            return;
        }
        self.doc.record_since("Move notes", drag.before);
    }

    /// Drain MIDI note-ons. Dropped while a dialog has the keyboard, so a
    /// kit doesn't type into a text field. While a layout is being mapped
    /// the note is stored on the highlighted item. Otherwise a layout plays
    /// only its mapped keys, and As played enters the note as it arrived.
    fn poll_midi(&mut self, ctx: &egui::Context) {
        self.midi_in.set_wake(ctx);
        let notes = self.midi_in.poll();
        if notes.is_empty() {
            return;
        }
        if self.dialog.is_some()
            || self.confirm.is_some()
            || self.notes.has_modal()
            || self.services.is_modal_open()
            || self.soundfonts.is_open()
            || self.sound_offer
            || ctx.egui_wants_keyboard_input()
        {
            return;
        }
        for note in notes {
            self.midi_note_on(note);
        }
    }

    fn midi_note_on(&mut self, note: u8) {
        if let Some(kind) = self.mapping {
            match self.settings.layout_maps.interpret(kind, note, self.armed, self.arm_from_click) {
                Some(crate::midi_map::MapAction::Learn(item)) => {
                    self.settings.layout_maps.assign(note, item);
                    self.arm_from_click = false;
                    self.armed = self.settings.layout_maps.next_unmapped(kind, Some(item));
                    self.preview_mapped(item);
                }
                Some(crate::midi_map::MapAction::Play(item)) => self.play_layout(item),
                None => {}
            }
            return;
        }
        if let Some(kind) = self.settings.input_layout {
            if let Some(item) = self.settings.layout_maps.get(kind, note) {
                self.play_layout(item);
            }
            return;
        }
        let track = self.editor.caret.track;
        if self.doc.song.track_is_percussion(track) {
            let e = self.editor.enter_drum(&mut self.doc, note);
            self.remember_midi(e.as_ref(), None, Some(note));
            self.preview(e);
        } else {
            let e = self.editor.enter_pitch(&mut self.doc, note as i32);
            self.remember_midi(e.as_ref(), Some(note as i32), None);
            self.preview(e);
        }
    }

    /// Remember a controller note so the neck, keyboard or pads light it.
    fn remember_midi(&mut self, entered: Option<&crate::editor::Entered>, pitch: Option<i32>, drum: Option<u8>) {
        let track = entered.map(|e| e.track).unwrap_or(self.editor.caret.track);
        let fret = entered.map(|e| (e.string, e.fret));
        self.midi_hold = Some(MidiHold { track, fret, pitch, drum });
    }

    /// Enter a mapped item. A drum layout writes on a drum track, and a
    /// keyboard or guitar layout writes on a pitched one, moving the caret
    /// there when the current track is the other kind.
    fn play_layout(&mut self, item: LayoutItem) {
        let drums = matches!(item, LayoutItem::Drum(_));
        let Some(track) = self.track_for(drums) else { return };
        if track != self.editor.caret.track {
            let c = self.editor.caret;
            self.editor.goto(&self.doc.song, track, c.measure, c.beat);
        }
        let entered = match item {
            LayoutItem::Pitch(pitch) => self.editor.enter_pitch(&mut self.doc, pitch as i32),
            LayoutItem::Fret { string, fret } => self.enter_guitar_fret(string, fret),
            LayoutItem::Drum(key) => self.editor.enter_drum(&mut self.doc, key),
        };
        let pitch = match item {
            LayoutItem::Pitch(p) => Some(p as i32),
            LayoutItem::Fret { string, fret } => self
                .doc
                .song
                .tracks
                .get(self.editor.caret.track)
                .and_then(|t| t.string_value(string).map(|open| open as i32 + fret as i32 + t.offset as i32)),
            LayoutItem::Drum(_) => None,
        };
        let drum = match item {
            LayoutItem::Drum(key) => Some(key),
            _ => None,
        };
        self.remember_midi(entered.as_ref(), pitch, drum);
        self.preview(entered);
    }

    /// The current track when it can hold `drums`, otherwise the first that can.
    fn track_for(&self, drums: bool) -> Option<usize> {
        let song = &self.doc.song;
        let current = self.editor.caret.track;
        if song.track_is_percussion(current) == drums {
            Some(current)
        } else {
            (0..song.tracks.len()).find(|&i| song.track_is_percussion(i) == drums)
        }
    }

    /// A guitar-layout position: that string and fret on a fretted track,
    /// or the same place on a standard guitar played as a pitch.
    fn enter_guitar_fret(&mut self, string: u8, fret: u8) -> Option<crate::editor::Entered> {
        let track_i = self.editor.caret.track;
        if self.doc.song.track_is_percussion(track_i) {
            return None;
        }
        let fretted = {
            let track = self.doc.song.tracks.get(track_i)?;
            self.doc.song.channel(track.channel_id).is_some_and(|c| tg_model::gm::is_fretted(c.program))
                && (string as usize) <= track.strings.len()
                && fret <= track.max_fret
        };
        if fretted {
            self.editor.set_fret(&mut self.doc, string, fret)
        } else {
            let open = *tg_model::tuning::GUITAR_STANDARD.get(usize::from(string).checked_sub(1)?)?;
            self.editor.enter_pitch(&mut self.doc, open as i32 + fret as i32)
        }
    }

    /// Hear a mapped item without writing it. Mapping is not note entry.
    fn preview_mapped(&mut self, item: LayoutItem) {
        let hold = std::time::Duration::from_millis(450);
        let track_i = self.editor.caret.track;
        let percussion = self.doc.song.track_is_percussion(track_i);
        match item {
            LayoutItem::Pitch(pitch) if !percussion => {
                self.playback.preview_keys(&self.doc.song, track_i, &[pitch as i32], hold);
            }
            LayoutItem::Fret { string, fret } if !percussion => {
                let fretted = self.doc.song.tracks.get(track_i).is_some_and(|track| {
                    let program = self.doc.song.channel(track.channel_id).map(|c| c.program);
                    program.is_some_and(tg_model::gm::is_fretted) && (string as usize) <= track.strings.len()
                });
                if fretted {
                    self.playback.preview(&self.doc.song, track_i, string, fret);
                } else if let Some(&open) = usize::from(string).checked_sub(1).and_then(|i| tg_model::tuning::GUITAR_STANDARD.get(i)) {
                    self.playback.preview_keys(&self.doc.song, track_i, &[open as i32 + fret as i32], hold);
                }
            }
            LayoutItem::Drum(key) => {
                if let Some(t) = (0..self.doc.song.tracks.len()).find(|&i| self.doc.song.track_is_percussion(i)) {
                    self.playback.preview(&self.doc.song, t, 1, key);
                }
            }
            _ => {}
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some()
            || self.confirm.is_some()
            || self.notes.has_modal()
            || self.services.is_modal_open()
            || self.soundfonts.is_open()
            || self.sound_offer
            || ctx.egui_wants_keyboard_input()
        {
            return;
        }
        let shortcut = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
        let ctrl = Modifiers::COMMAND;

        // Shortcuts match with extra Shift held, so the Shift variants go first.
        if shortcut(ctrl, Key::Y) || shortcut(ctrl | Modifiers::SHIFT, Key::Z) {
            self.doc.redo();
            self.after_edit();
        }
        if shortcut(ctrl, Key::Z) {
            self.doc.undo();
            self.after_edit();
        }
        if shortcut(ctrl, Key::T) {
            self.toggle_tuner();
        }
        if shortcut(ctrl, Key::P) {
            self.open_print();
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
        if shortcut(ctrl | Modifiers::SHIFT, Key::ArrowRight) {
            self.editor.extend_measure(&self.doc.song, 1);
        }
        if shortcut(ctrl | Modifiers::SHIFT, Key::ArrowLeft) {
            self.editor.extend_measure(&self.doc.song, -1);
        }
        if shortcut(ctrl, Key::ArrowRight) {
            self.editor.move_measure(&self.doc.song, 1);
        }
        if shortcut(ctrl, Key::ArrowLeft) {
            self.editor.move_measure(&self.doc.song, -1);
        }
        if shortcut(ctrl | Modifiers::SHIFT, Key::V) && self.editor.clipboard.is_some() {
            self.dialog = Some(Dialog::PasteSpecial(PasteOptions::default()));
        }
        if shortcut(ctrl, Key::A) {
            self.editor.select_all(&self.doc.song);
        }
        if shortcut(ctrl, Key::L) {
            self.toggle_loop_selection();
        }

        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            match ev {
                // The platform turns Ctrl+C/X/V (and Ctrl/Shift+Insert,
                // Shift+Delete) into these.
                egui::Event::Copy => self.copy(ctx, false),
                egui::Event::Cut => self.copy(ctx, true),
                egui::Event::Paste(text) => {
                    if let Some(clip) = Clip::decode_text(&text) {
                        self.editor.clipboard = Some(clip);
                    }
                    self.paste();
                }
                egui::Event::PasteImage(_) => self.paste(),
                egui::Event::Key { key, pressed: true, modifiers, .. }
                    if !modifiers.command && (!modifiers.alt || matches!(key, Key::ArrowUp | Key::ArrowDown)) =>
                {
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
        // On a drum track the kit letters enter drums. Shift+Y stays lyrics;
        // A, G and L stay accent, ghost and tie (they are not kit keys).
        if !m.shift
            && self.doc.song.track_is_percussion(self.editor.caret.track)
            && let Some(ch) = letter_key(key)
            && let Some(drum) = drums::from_shortcut(ch)
        {
            let e = self.editor.toggle_drum(&mut self.doc, drum);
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
            Key::C => {
                self.open_chord_editor();
                return;
            }
            Key::Y => {
                if m.shift {
                    self.open_lyrics_panel();
                } else {
                    self.start_lyric_typing();
                }
                return;
            }
            Key::W => toggle(Toggle::TremoloBar),
            _ => None,
        };
        if let Some(t) = t {
            self.editor.toggle(&mut self.doc, t);
            return;
        }
        match key {
            Key::Space => self.toggle_play(),
            Key::Escape if self.editor.selection.is_some() => self.editor.selection = None,
            Key::Escape => self.stop(),
            Key::ArrowRight if m.shift => self.editor.extend_beat(&song, 1),
            Key::ArrowLeft if m.shift => self.editor.extend_beat(&song, -1),
            Key::ArrowRight => {
                if self.editor.at_song_end(&song) {
                    self.editor.append_measure(&mut self.doc);
                } else {
                    self.editor.move_beat(&song, 1);
                }
            }
            Key::ArrowLeft => self.editor.move_beat(&song, -1),
            Key::ArrowUp if m.alt => self.editor.move_string(&song, -1),
            Key::ArrowDown if m.alt => self.editor.move_string(&song, 1),
            Key::ArrowUp => {
                let e = self.editor.transpose(&mut self.doc, 1);
                self.preview(e);
            }
            Key::ArrowDown => {
                let e = self.editor.transpose(&mut self.doc, -1);
                self.preview(e);
            }
            Key::Home => self.editor.goto(&song, self.editor.caret.track, 0, 0),
            Key::End => self.editor.goto(&song, self.editor.caret.track, song.headers.len().saturating_sub(1), 0),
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
                let c = self.editor.caret;
                self.editor.goto(&self.doc.song, t, c.measure, c.beat);
            }
            PanelAction::SelectMeasure(m) => {
                self.editor.goto(&self.doc.song, self.editor.caret.track, m, 0);
                if self.playback.is_playing() {
                    let tick = self.doc.song.headers[m].start;
                    let rev = self.doc.revision;
                    self.playback.play_from(&self.doc.song, rev, m, tick);
                }
            }
            PanelAction::Fret { string, fret } => {
                if self.mapping == Some(LayoutKind::Guitar) {
                    self.armed = Some(LayoutItem::Fret { string, fret });
                    self.arm_from_click = true;
                } else {
                    let e = self.editor.set_fret(&mut self.doc, string, fret);
                    self.preview(e);
                }
            }
            PanelAction::Key(pitch) => {
                if self.mapping == Some(LayoutKind::Keyboard)
                    && let Ok(pitch) = u8::try_from(pitch)
                {
                    self.armed = Some(LayoutItem::Pitch(pitch));
                    self.arm_from_click = true;
                } else if self.mapping != Some(LayoutKind::Keyboard) {
                    let e = self.editor.enter_pitch(&mut self.doc, pitch);
                    self.preview(e);
                }
            }
            PanelAction::Drum(key) => {
                if self.mapping == Some(LayoutKind::Drums) {
                    self.armed = Some(LayoutItem::Drum(key));
                    self.arm_from_click = true;
                } else {
                    let e = self.editor.toggle_drum(&mut self.doc, key);
                    self.preview(e);
                }
            }
            PanelAction::MappingDone => {
                self.mapping = None;
                self.armed = None;
                self.arm_from_click = false;
            }
            PanelAction::MappingClear => self.clear_input_layout(),
            PanelAction::AuditionFret { string, fret } => {
                let t = self.editor.caret.track;
                if !self.doc.song.track_is_percussion(t) {
                    self.playback.preview(&self.doc.song, t, string, fret);
                }
            }
            PanelAction::AuditionKey(pitch) => {
                let t = self.editor.caret.track;
                if !self.doc.song.track_is_percussion(t) {
                    self.playback.preview_keys(&self.doc.song, t, &[pitch], std::time::Duration::from_millis(700));
                }
            }
            PanelAction::AuditionDrum(key) => {
                if let Some(t) = self.track_for(true) {
                    self.playback.preview(&self.doc.song, t, 1, key);
                }
            }
            PanelAction::InstrumentView(kind) => {
                let t = self.editor.caret.track;
                self.view_choice.set(&self.doc.song, t, kind);
            }
            PanelAction::TrackMute(t, on) => {
                self.doc.tweak(|s| s.tracks[t].mute = on);
                self.playback.update_tracks(&self.doc.song);
            }
            PanelAction::TrackSolo(t, on) => {
                self.doc.tweak(|s| s.tracks[t].solo = on);
                self.playback.update_tracks(&self.doc.song);
                // a soloed instrument silences unsoloed audio tracks too
                self.audio.dirty = true;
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
            PanelAction::DuplicateTrack(t) => self.duplicate_track(t),
            PanelAction::MoveTrack { from, to } => self.move_track(from, to),
            PanelAction::RemoveTrack(t) => self.remove_track(t),
            PanelAction::ShowInMultiTrack(t, show) => self.show_in_multi_track(t, show),
            PanelAction::AddAudioTrack => self.import_audio_dialog(),
            PanelAction::AudioVolume(i, v) => self.edit_audio(i, |r| r.volume = v),
            PanelAction::AudioMute(i, on) => self.edit_audio(i, |r| r.mute = on),
            PanelAction::AudioSolo(i, on) => self.edit_audio(i, |r| r.solo = on),
            PanelAction::AudioEdit(i) => self.audio.editing = Some(i),
            PanelAction::AudioRemove(i) => self.remove_audio_track(i),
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

    /// Show or hide a track in the all-tracks view. Hiding the caret's track
    /// moves the caret to the nearest track still shown.
    fn show_in_multi_track(&mut self, t: usize, show: bool) {
        let n = self.doc.song.tracks.len();
        self.score.hidden.retain(|&h| h != t && h < n);
        if !show {
            self.score.hidden.push(t);
            if self.score.hidden.len() >= n {
                // keep at least one track
                self.score.hidden.retain(|&h| h != t);
                self.notify("At least one track stays in the all-tracks view", false);
                return;
            }
            if self.score.multi_track && self.editor.caret.track == t {
                let c = self.editor.caret;
                let next = (0..n).filter(|i| !self.score.hidden.contains(i)).min_by_key(|i| i.abs_diff(t)).unwrap_or(0);
                self.editor.goto(&self.doc.song.clone(), next, c.measure, 0);
            }
        }
    }

    fn remove_track(&mut self, t: usize) {
        if self.doc.edit_song("Remove track", |s| s.remove_track(t)) {
            if self.editor.caret.track > t {
                self.editor.caret.track -= 1;
            }
            self.after_track_list_change();
        }
    }

    fn duplicate_track(&mut self, t: usize) {
        let mut new = None;
        self.doc.edit_song("Duplicate track", |s| {
            new = s.duplicate_track(t);
            new.is_some()
        });
        if let Some(i) = new {
            self.editor.caret.track = i;
            self.after_track_list_change();
        }
    }

    fn move_track(&mut self, from: usize, to: usize) {
        if self.doc.edit_song("Move track", |s| s.move_track(from, to)) {
            // the caret stays on the track it was on
            let c = &mut self.editor.caret.track;
            if *c == from {
                *c = to;
            } else if from < *c && to >= *c {
                *c -= 1;
            } else if from > *c && to <= *c {
                *c += 1;
            }
            self.after_track_list_change();
        }
    }

    fn after_track_list_change(&mut self) {
        self.view_choice.clear();
        self.score.hidden.clear();
        self.editor.caret.clamp(&self.doc.song);
        self.playback.update_tracks(&self.doc.song);
    }

    fn open_track_dialog(&mut self, t: usize) {
        let track = &self.doc.song.tracks[t];
        let channel = self.doc.song.channel(track.channel_id).cloned().unwrap_or_else(|| Channel::new(track.channel_id, 25));
        self.dialog = Some(Dialog::Track { index: t, props: dialogs::TrackProps::of(track), channel });
        self.track_edit_before = Some(((*self.doc.song).clone(), self.doc.dirty));
        self.tuning_ask = None;
    }

    /// Apply track properties right away: the score and the next rebuild see
    /// them at once, and an instrument change is sent to the synth directly so
    /// it is heard without waiting for the rebuild.
    fn apply_track_props(&mut self, index: usize, props: &dialogs::TrackProps, channel: &Channel) {
        let old = self.doc.song.channel(channel.id).cloned();
        self.doc.tweak(|s| {
            if let Some(t) = s.tracks.get_mut(index) {
                props.apply_to(t);
            }
            match s.channel_mut(channel.id) {
                Some(c) => *c = channel.clone(),
                None => s.channels.push(channel.clone()),
            }
        });
        if old.as_ref().is_none_or(|o| o.program != channel.program || o.bank != channel.bank) {
            self.live_program(channel);
        }
        self.editor.caret.clamp(&self.doc.song);
    }

    fn live_program(&mut self, channel: &Channel) {
        use tg_midi::MidiMessage;
        let route = self.playback.player.sequence().router.route(channel.id);
        let mut chans = vec![route.main];
        if route.effect != route.main {
            chans.push(route.effect);
        }
        for ch in chans {
            if ch != tg_midi::message::PERCUSSION_CHANNEL {
                let bank = channel.bank.min(127);
                self.playback.player.send_now(MidiMessage::ControlChange {
                    channel: ch,
                    controller: tg_midi::message::cc::BANK_SELECT,
                    value: bank,
                });
            }
            self.playback.player.send_now(MidiMessage::ProgramChange { channel: ch, program: channel.program & 127 });
        }
    }

    /// The track dialog closed without OK: undo its live changes.
    fn cancel_track_dialog(&mut self) {
        self.tuning_ask = None;
        if let Some((before, was_dirty)) = self.track_edit_before.take() {
            let channels = before.channels.clone();
            self.doc.revert_to(before);
            self.doc.dirty = was_dirty;
            for c in &channels {
                self.live_program(c);
            }
            self.editor.caret.clamp(&self.doc.song);
        }
    }

    /// One undo step for everything edited since the dialog opened, then
    /// further OKs compare against this accepted song.
    fn finish_track_commit(&mut self, before: Song) {
        self.doc.record_since("Track properties", before);
        self.track_edit_before = Some(((*self.doc.song).clone(), self.doc.dirty));
    }

    /// A pitched string track (guitar, bass, anything that is not a kit)
    /// whose open strings changed since the dialog opened or the last OK,
    /// and which already has notes.
    fn tuning_change_should_ask(&self, index: usize) -> bool {
        let Some((before, _)) = &self.track_edit_before else { return false };
        let Some(old) = before.tracks.get(index) else { return false };
        let Some(new) = self.doc.song.tracks.get(index) else { return false };
        old.strings != new.strings
            && !before.track_is_percussion(index)
            && !self.doc.song.track_is_percussion(index)
            && track_has_notes(old)
    }

    fn answer_tuning(&mut self, transpose: bool) {
        let Some(ask) = self.tuning_ask.take() else { return };
        if transpose && let Some(old) = self.track_edit_before.as_ref().and_then(|(s, _)| s.tracks.get(ask.index).cloned()) {
            self.doc.tweak(|s| s.transpose_to_tuning(ask.index, &old));
            self.editor.caret.clamp(&self.doc.song);
        }
        if let Some((before, _)) = self.track_edit_before.take() {
            self.finish_track_commit(before);
        }
    }

    /// "Shift the frets?" after a tuning change. Escape and dismissing the
    /// window keep the fret numbers.
    fn ask_tuning(&mut self, ctx: &egui::Context, t: Tokens) {
        let Some(ask) = self.tuning_ask.as_mut() else { return };
        let accept_keys = !ask.just_opened;
        ask.just_opened = false;
        enum Choice {
            Transpose,
            Keep,
        }
        let mut choice = None;
        let modal = egui::Modal::new(egui::Id::unique("transpose_tuning")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new("Transpose the tablature?").size(16.0).strong().color(t.text));
            ui.add_space(4.0);
            ui.label(RichText::new("The tuning changed. Shift the frets so the notes keep the same pitch?").color(t.text_muted));
            ui.add_space(14.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let size = vec2(120.0, 28.0);
                let yes = egui::Button::new(RichText::new("Transpose").color(egui::Color32::WHITE)).fill(t.accent).min_size(size);
                if ui.add(yes).clicked() || (accept_keys && ui.input(|i| i.key_pressed(Key::Enter))) {
                    choice = Some(Choice::Transpose);
                }
                if ui.add(egui::Button::new("Keep frets").min_size(size)).clicked()
                    || (accept_keys && ui.input(|i| i.key_pressed(Key::Escape)))
                {
                    choice = Some(Choice::Keep);
                }
            });
        });
        if choice.is_none() && modal.should_close() {
            choice = Some(Choice::Keep);
        }
        match choice {
            None => {}
            Some(Choice::Transpose) => self.answer_tuning(true),
            Some(Choice::Keep) => self.answer_tuning(false),
        }
    }

    fn apply_dialog(&mut self, r: DialogResult) {
        match r {
            DialogResult::SongInfo(info) => {
                self.doc.edit_song("Song properties", |s| {
                    s.info = info;
                    true
                });
            }
            DialogResult::Track { index, props, channel, commit } => {
                self.apply_track_props(index, &props, &channel);
                if commit && self.tuning_change_should_ask(index) && self.tuning_ask.is_none() {
                    self.tuning_ask = Some(TuningAsk { index, just_opened: true });
                } else if commit
                    && self.tuning_ask.is_none()
                    && let Some((before, _)) = self.track_edit_before.take()
                {
                    self.finish_track_commit(before);
                }
            }
            DialogResult::Tempo { measure, bpm, to_end } => {
                self.set_song_tempo(measure, bpm, to_end);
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
            DialogResult::PasteSpecial(opts) => self.paste_with(opts),
        }
    }
}

fn is_export_only(p: &Path) -> bool {
    matches!(
        tg_io::SaveFormat::from_path(p),
        Some(tg_io::SaveFormat::Midi | tg_io::SaveFormat::MusicXml | tg_io::SaveFormat::Ascii | tg_io::SaveFormat::LilyPond)
    )
}

fn clock(s: f64) -> String {
    let s = s.max(0.0);
    format!("{}:{:04.1}", (s / 60.0) as u32, s % 60.0)
}

impl App {
    /// Opens what a developer snapshot should show (see `snapshot.rs`).
    #[cfg(feature = "snapshot")]
    fn snapshot_action(&mut self, action: Option<&str>) {
        for a in action.unwrap_or_default().split(',') {
            match a.trim() {
                "multi" => self.score.multi_track = true,
                "diagrams" => self.score.chord_diagrams = true,
                "horizontal" => self.score.horizontal = true,
                "follow-center" => self.score.horizontal_follow = crate::score_view::HorizontalFollow::Center,
                "follow-left" => self.score.horizontal_follow = crate::score_view::HorizontalFollow::Left,
                "play" => self.toggle_play(),
                "tab-only" => self.score.show_notation = false,
                "lyrics-panel" => self.open_lyrics_panel(),
                "print" => self.open_print(),
                "chord" => self.open_chord_editor(),
                "tuner" => self.toggle_tuner(),
                "audio" => self.open_audio_export(),
                "audio-solo" => self.edit_audio(0, |r| r.solo = true),
                a if a.starts_with("audio-offset:") => {
                    if let Ok(v) = a[13..].parse::<f64>() {
                        self.edit_audio(0, |r| r.offset += v);
                    }
                }
                a if a.starts_with("speed:") => {
                    if let Ok(v) = a[6..].parse::<f64>() {
                        self.playback.set_manual_speed(v);
                    }
                }
                a if a.starts_with("export-audio:") => {
                    // export-audio:<ext>:<folder>
                    if let Some((ext, folder)) = a[13..].split_once(':') {
                        self.snapshot_export(ext, PathBuf::from(folder));
                    }
                }
                "ffmpeg-offer" => self.audio.ffmpeg_prompt = Some(audio_tracks::NeedsFfmpeg::Import(Vec::new())),
                "updater" => self.services.open_updater(),
                "support" => self.services.open_support(),
                a if a.starts_with("import:") => {
                    self.import_audio(vec![PathBuf::from(&a[7..])]);
                    self.audio.editing = Some(0);
                }
                a if a.starts_with("hide:") => {
                    if let Ok(t) = a[5..].parse::<usize>() {
                        self.show_in_multi_track(t, false);
                    }
                }
                "track-dialog-dropc" => {
                    // a tuning that matches no preset, plus one saved preset
                    self.open_track_dialog(self.editor.caret.track);
                    if let Some(Dialog::Track { props, .. }) = &mut self.dialog {
                        props.strings = [62u8, 57, 53, 48, 43, 36].iter().map(|&value| GuitarString { value }).collect();
                    }
                    let baritone: Vec<GuitarString> = [59u8, 54, 50, 45, 40, 35].iter().map(|&value| GuitarString { value }).collect();
                    crate::tunings::save(&mut self.settings.tuning_presets, "Baritone B", &baritone);
                }
                #[cfg(windows)]
                a if a.starts_with("gdi-pdf:") => {
                    // print through "Microsoft Print to PDF" into a file, synchronously
                    self.open_print();
                    let song = self.doc.song.clone();
                    let pages = self.print.pages(&song, self.doc.revision, &self.settings.print).clone();
                    match crate::printer::job_to_file("Microsoft Print to PDF", &a[8..]) {
                        Some(job) => {
                            eprintln!("gdi print: {:?}", crate::printer::print(job, "snapshot", &pages, &song, self.score.music_font))
                        }
                        None => eprintln!("gdi print: no PDF printer"),
                    }
                }
                "type-lyrics" => self.start_lyric_typing(),
                a if a.starts_with("bar:") => {
                    if let Ok(m) = a[4..].parse::<usize>() {
                        let c = self.editor.caret;
                        self.editor.goto(&self.doc.song.clone(), c.track, m.saturating_sub(1), 0);
                    }
                }
                a if a.starts_with("track:") => {
                    if let Ok(t) = a[6..].parse::<usize>() {
                        self.editor.caret.track = t.min(self.doc.song.tracks.len().saturating_sub(1));
                    }
                }
                _ => {}
            }
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(feature = "snapshot")]
        if let Some(s) = &mut self.snapshot {
            let first = s.tick(ctx);
            let (a1, a2, second) = (s.action.clone(), s.action2.clone(), s.second());
            if first {
                self.snapshot_action(a1.as_deref());
            }
            if second && a2.is_some() {
                self.snapshot_action(a2.as_deref());
            }
        }
        // housekeeping that must run even when nothing is drawn
        let song = self.doc.song.clone();
        self.sync_trainer();
        self.loop_follows_selection(ctx);
        self.playback.sync(&song, self.doc.revision);
        if self.playback.poll(&song) && self.playback.loop_region.is_none() {
            // reached the end: back to where playback starts, like Stop
            self.score.reveal_caret();
        }
        self.playback.tick_preview();
        if self.playback.is_playing() || self.playback.player.is_counting_in() {
            ctx.request_repaint();
        } else if matches!(self.playback.status(), Status::Loading(_)) || self.playback.is_stale(self.doc.revision) {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }

        self.poll_file_dialogs();
        #[cfg(target_os = "android")]
        self.poll_android_events(ctx);
        self.poll_printing(ctx);
        self.audio_tracks_tick(ctx);
        // delayed update check; closing to install a downloaded update
        self.services.tick(ctx);
        // SoundFont downloads finish even with their window closed
        let actions = self.soundfonts.tick(ctx);
        self.apply_soundfont_actions(actions);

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
        // dropped audio files become audio tracks; a song or project opens
        let (audio, other): (Vec<PathBuf>, Vec<PathBuf>) = dropped.into_iter().partition(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| tg_audio::read::IMPORT_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
        });
        if !audio.is_empty() {
            self.import_audio(audio);
        }
        if let Some(p) = other.into_iter().next() {
            self.guard_discard(AfterDiscard::Open(Some(p)));
        }
        let title = crate::build_info::window_title(Some(&self.doc.title()));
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
        self.poll_midi(&ctx);
        self.handle_keys(&ctx);

        let tk = Tokens::of(ui);
        let bar = |x: i8, y: i8| egui::Frame::new().fill(tk.canvas).inner_margin(egui::Margin::symmetric(x, y));
        egui::Panel::top("top_bar").exact_size(chrome::TOP_BAR_HEIGHT).frame(bar(10, 0)).show(ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("status").exact_size(chrome::STATUS_BAR_HEIGHT).frame(bar(12, 0)).show(ui, |ui| self.status_bar(ui));

        let song = self.doc.song.clone();
        let play = if self.playback.is_playing() { self.playback.score_position(&song) } else { None };
        let mut actions = Vec::new();

        let hovered_measure = if self.settings.show_tracks {
            egui::Panel::bottom("tracks")
                .resizable(true)
                .default_size(140.0)
                .min_size(64.0)
                .frame(bar(12, 8))
                .show(ui, |ui| {
                    let view = panels::TrackListView {
                        selected: self.editor.caret.track,
                        caret_measure: self.editor.caret.measure,
                        playing_measure: play.map(|p| p.0),
                        hidden: self.score.hidden.clone(),
                        audio: self.audio_rows(&song),
                    };
                    panels::tracks(ui, &song, &view, &mut actions)
                })
                .inner
        } else {
            None
        };
        self.score.measure_preview(&ctx, &song, self.doc.revision, hovered_measure, self.settings.dark);
        if self.mapping.is_some() {
            let h = self.mapping_panel_height();
            egui::Panel::bottom("instrument").resizable(false).exact_size(h).frame(bar(12, 8)).show(ui, |ui| {
                self.mapping_panel(ui, &mut actions);
            });
        } else if self.settings.show_fretboard {
            let c = self.editor.caret;
            if song.track_is_percussion(c.track) {
                egui::Panel::bottom("instrument").resizable(false).exact_size(128.0).frame(bar(12, 8)).show(ui, |ui| {
                    let measure = play.map(|p| p.0).unwrap_or(c.measure);
                    let in_measure = self.fret_measure.get(&song, self.doc.revision, c.track, measure).to_vec();
                    let lit_pairs: Vec<(u8, u8)> = if play.is_some() {
                        let player = &self.playback.player;
                        crate::fret_notes::sounding_positions(player.sequence(), &song, c.track, self.playback.transpose, player.position())
                    } else {
                        song.beat(c.beat_ref())
                            .map(|b| b.voices[c.voice].notes.iter().map(|n| (n.string, n.fret)).collect())
                            .unwrap_or_default()
                    };
                    let present: Vec<u8> = in_measure.iter().map(|((_, fret), _)| *fret).collect();
                    let mut lit: Vec<u8> = lit_pairs.iter().map(|(_, f)| *f).collect();
                    if let Some(h) = &self.midi_hold
                        && h.track == c.track
                        && let Some(d) = h.drum
                        && !lit.contains(&d)
                    {
                        lit.push(d);
                    }
                    egui::ScrollArea::horizontal().show(ui, |ui| {
                        panels::drum_pads(ui, &present, &lit, None, &[], &mut actions);
                    });
                });
            } else {
                let kind = self.view_choice.get(&song, c.track);
                let panel_h = match kind {
                    ViewKind::Neck => song.tracks[c.track].strings.len() as f32 * 15.0 + 34.0,
                    ViewKind::Keys => 112.0,
                };
                egui::Panel::bottom("instrument").resizable(false).exact_size(panel_h).frame(bar(12, 8)).show(ui, |ui| {
                    let track = &song.tracks[c.track];
                    // the whole measure (the playing one, else the caret's) stays marked, dimmed;
                    // the caret's beat (stopped) or what sounds right now (playing) is lit
                    let measure = play.map(|p| p.0).unwrap_or(c.measure);
                    let in_measure = self.fret_measure.get(&song, self.doc.revision, c.track, measure).to_vec();
                    let mut lit: Vec<(u8, u8)> = if play.is_some() {
                        let player = &self.playback.player;
                        crate::fret_notes::sounding_positions(player.sequence(), &song, c.track, self.playback.transpose, player.position())
                    } else {
                        song.beat(c.beat_ref())
                            .map(|b| b.voices[c.voice].notes.iter().map(|n| (n.string, n.fret)).collect())
                            .unwrap_or_default()
                    };
                    if let Some(h) = &self.midi_hold
                        && h.track == c.track
                        && let Some(pos) = h.fret
                        && !lit.contains(&pos)
                    {
                        lit.push(pos);
                    }
                    ui.horizontal_top(|ui| {
                        panels::instrument_switch(ui, kind, &mut actions);
                        ui.add_space(6.0);
                        match kind {
                            ViewKind::Neck => {
                                let marks = panels::FretMarks {
                                    measure: &in_measure,
                                    lit: &lit,
                                    playing: play.is_some(),
                                    mapped: &[],
                                    armed: None,
                                };
                                panels::fretboard(ui, track, &marks, c.string, &mut actions);
                            }
                            ViewKind::Keys => {
                                let measure = crate::instrument_view::measure_pitches(track, &in_measure);
                                let mut lit = crate::instrument_view::pitches(track, &lit);
                                if let Some(h) = &self.midi_hold
                                    && h.track == c.track
                                    && let Some(p) = h.pitch
                                    && !lit.contains(&p)
                                {
                                    lit.push(p);
                                }
                                let track_range = self.key_range.get(&song, self.doc.revision, c.track);
                                let marks =
                                    panels::KeyMarks { measure: &measure, lit: &lit, playing: play.is_some(), mapped: &[], armed: None };
                                panels::keyboard(ui, track_range, &marks, &mut actions);
                            }
                        }
                    });
                });
            }
        }
        if self.settings.show_inspector {
            egui::Panel::left("inspector").resizable(false).exact_size(224.0).frame(bar(12, 10)).show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| panels::palette(ui, &song, &self.editor, &mut actions));
            });
        }

        let moving = moving_notes(&song, &self.editor);
        let score_rect = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let frame = ScoreFrame {
                    song: &song,
                    revision: self.doc.revision,
                    caret: self.editor.caret,
                    selection: self.editor.span(&song),
                    can_paste: self.editor.clipboard.is_some(),
                    play,
                    playing: play.is_some(),
                    dark: self.settings.dark,
                    moving: &moving,
                };
                match self.score.ui(ui, &frame) {
                    Some(ScoreAction::SetCaret { track, measure, beat, string, extend, jump, drum, voice, focus_note }) => {
                        if extend {
                            self.editor.extend_to(&song, track, measure, beat);
                        } else {
                            self.editor.goto(&song, track, measure, beat);
                        }
                        if let Some(v) = voice {
                            self.editor.caret.voice = v.min(1);
                        }
                        if let Some(s) = string {
                            self.editor.caret.string = s;
                            self.editor.caret.clamp(&song);
                        }
                        if focus_note {
                            self.editor.note_focus = string;
                        }
                        if let Some(key) = drum.filter(|_| !extend) {
                            let e = self.editor.toggle_drum(&mut self.doc, key);
                            if let Some(e) = &e {
                                self.editor.note_focus = Some(e.string);
                                self.editor.caret.string = e.string;
                            }
                            self.preview(e);
                        }
                        if jump && self.playback.is_playing() {
                            let tick = self.editor.caret.tick(&song);
                            self.playback.jump_to(&song, self.editor.caret.measure, tick);
                        }
                    }
                    Some(ScoreAction::EnterStaff { track, measure, beat, step }) => {
                        self.editor.goto(&song, track, measure, beat);
                        let e = self.editor.enter_staff_step(&mut self.doc, step);
                        if let Some(e) = &e {
                            self.editor.note_focus = Some(e.string);
                            self.editor.caret.string = e.string;
                        }
                        self.preview(e);
                        if self.playback.is_playing() {
                            let tick = self.editor.caret.tick(&song);
                            self.playback.jump_to(&song, self.editor.caret.measure, tick);
                        }
                    }
                    Some(ScoreAction::PitchGrab { track, measure, beat, voice, string, step, selection }) => {
                        self.begin_pitch_drag(Grabbed { track, measure, beat, voice, string, step, selection });
                    }
                    Some(ScoreAction::PitchMove { step }) => self.nudge_pitch(step),
                    Some(ScoreAction::PitchDrop { step }) => self.finish_pitch(step),
                    Some(ScoreAction::Command(cmd)) => self.score_command(ui.ctx(), cmd),
                    None => {}
                }
            })
            .response
            .rect;

        for a in actions {
            self.apply_panel(a);
        }
        self.lyric_field(&ctx);
        self.lyrics_panel(&ctx);
        self.chord_editor_window(&ctx);
        self.tuner_window(&ctx);
        self.amp_window(&ctx);
        self.poll_amp_sync();
        self.audio_export_window(&ctx);
        self.ffmpeg_window(&ctx);
        self.audio_track_window(&ctx);
        if let Some(a) =
            self.print.show(&ctx, &song, self.doc.revision, &mut self.settings.print, self.settings.dark, self.score.music_font)
        {
            match a {
                crate::print_window::PrintAction::ExportPdf => self.export_pdf(),
                crate::print_window::PrintAction::Print => self.print_pages(),
            }
        }

        // dialogs. While the tuning question is up, the track window stays
        // undrawn so its Enter and Escape don't answer both at once.
        if self.tuning_ask.is_none()
            && let Some(mut d) = self.dialog.take()
        {
            let mut close = false;
            let is_track = matches!(d, Dialog::Track { .. });
            if let Some(r) = dialogs::show(&ctx, &mut d, &mut close, &mut self.settings.tuning_presets) {
                self.apply_dialog(r);
            }
            if !close {
                self.dialog = Some(d);
            } else if is_track {
                // OK already took the snapshot; anything left means Cancel/close
                self.cancel_track_dialog();
            }
        }
        self.ask_tuning(&ctx, tk);
        if let Some(then) = self.confirm.take() {
            self.confirm_discard(&ctx, then, tk);
        }
        self.services.show(&ctx, score_rect);
        self.sound_offer(&ctx, tk);
        self.font_tip(&ctx, score_rect);
        // with a MIDI port selected no SoundFont is in use
        let current = if self.settings.midi_port.is_none() { self.settings.soundfont.clone() } else { None };
        let system_synth = self.settings.midi_port.as_deref().is_some_and(tg_player::is_system_synth);
        let sf = soundfont_window::Context {
            current: current.as_deref(),
            system_synth,
            song: &song,
            from_measure: self.editor.caret.measure,
            volume: self.settings.master_volume,
        };
        let actions = self.soundfonts.show(&ctx, &sf);
        self.apply_soundfont_actions(actions);
        self.notes.show(&ctx, chrome::TOP_BAR_HEIGHT);

        // remember view settings
        self.settings.zoom = self.score.zoom;
        self.settings.show_notation = self.score.show_notation;
        self.settings.show_tab = self.score.show_tab;
        self.settings.show_lyrics = self.score.show_lyrics;
        self.settings.chord_diagrams = self.score.chord_diagrams;
        self.settings.horizontal = self.score.horizontal;
        self.settings.horizontal_follow = self.score.horizontal_follow;
        self.settings.multi_track = self.score.multi_track;
        self.settings.follow = self.score.follow;
        self.settings.metronome = self.playback.metronome;
        self.settings.metronome_volume = self.playback.metronome_volume;
        self.settings.count_in = self.playback.count_in;
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        self.ui_ms = if self.ui_ms == 0.0 { ms } else { self.ui_ms * 0.9 + ms * 0.1 };
        crate::links::open_requested(&ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        // developer snapshots must not change the user's preferences
        #[cfg(feature = "snapshot")]
        if self.snapshot.is_some() {
            return;
        }
        eframe::set_value(storage, SETTINGS_KEY, &self.settings);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.playback.stop();
        self.services.on_exit();
    }

    #[cfg(target_os = "android")]
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        crate::android::insets::apply(ctx, raw_input);
    }

    #[cfg(target_os = "android")]
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let t = Tokens::for_dark(self.settings.dark);
        t.canvas.to_normalized_gamma_f32()
    }
}

fn after_discard_to_action(a: AfterDiscard) -> crate::file_dialog::AfterSaveAction {
    match a {
        AfterDiscard::New => crate::file_dialog::AfterSaveAction::New,
        AfterDiscard::Open(p) => crate::file_dialog::AfterSaveAction::Open(p),
        AfterDiscard::Quit => crate::file_dialog::AfterSaveAction::Quit,
    }
}

fn action_to_after_discard(a: crate::file_dialog::AfterSaveAction) -> AfterDiscard {
    match a {
        crate::file_dialog::AfterSaveAction::New => AfterDiscard::New,
        crate::file_dialog::AfterSaveAction::Open(p) => AfterDiscard::Open(p),
        crate::file_dialog::AfterSaveAction::Quit => AfterDiscard::Quit,
    }
}

#[cfg(target_os = "android")]
impl App {
    fn poll_android_events(&mut self, ctx: &egui::Context) {
        crate::android::wake::register(ctx);
        for path in crate::android::files::take_opened() {
            let is_audio = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| tg_audio::read::IMPORT_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)));
            if is_audio {
                self.import_audio(vec![path]);
            } else {
                self.guard_discard(AfterDiscard::Open(Some(path)));
            }
        }
        if crate::android::platform::take_back() {
            if !self.dismiss_top_overlay() {
                crate::android::platform::to_background();
            }
        }
    }

    /// Closes the topmost open modal/floating window on Android Back press.
    fn dismiss_top_overlay(&mut self) -> bool {
        if self.confirm.take().is_some() {
            return true;
        }
        if self.tuning_ask.take().is_some() {
            return true;
        }
        if self.dialog.take().is_some() {
            return true;
        }
        if self.chord_editor.take().is_some() {
            return true;
        }
        if self.amp.open {
            self.amp.open = false;
            return true;
        }
        if self.tuner.open {
            self.close_tuner();
            return true;
        }
        if self.audio_export.open {
            self.audio_export.open = false;
            return true;
        }
        if self.print.open {
            self.print.open = false;
            return true;
        }
        if self.sound_offer {
            self.sound_offer = false;
            self.settings.sound_offer_seen = true;
            return true;
        }
        if self.lyrics_panel.open {
            self.lyrics_panel.open = false;
            return true;
        }
        false
    }
}

fn track_has_notes(track: &Track) -> bool {
    track.measures.iter().any(|m| m.beats.iter().any(|b| b.voices.iter().any(|v| !v.notes.is_empty())))
}

/// A letter key as its character, so drum shortcuts can share one table.
fn letter_key(key: Key) -> Option<char> {
    Some(match key {
        Key::A => 'A',
        Key::B => 'B',
        Key::C => 'C',
        Key::D => 'D',
        Key::E => 'E',
        Key::F => 'F',
        Key::G => 'G',
        Key::H => 'H',
        Key::I => 'I',
        Key::J => 'J',
        Key::K => 'K',
        Key::L => 'L',
        Key::M => 'M',
        Key::N => 'N',
        Key::O => 'O',
        Key::P => 'P',
        Key::Q => 'Q',
        Key::R => 'R',
        Key::S => 'S',
        Key::T => 'T',
        Key::U => 'U',
        Key::V => 'V',
        Key::W => 'W',
        Key::X => 'X',
        Key::Y => 'Y',
        Key::Z => 'Z',
        _ => return None,
    })
}
