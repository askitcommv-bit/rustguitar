//! Shared menu command model, dynamic menu state snapshot, stable ID encoding,
//! and platform shortcut label formatting.
//!
//! Both the in-window egui menus (`app/menus.rs`) and the native macOS menu bar
//! (`app/macos_menu.rs`) dispatch `MenuCommand` through `App::execute_menu_command`,
//! so menu actions stay in one place across all platforms.

use super::{AfterDiscard, App};
use crate::dialogs::Dialog;
use crate::midi_map::LayoutKind;
use crate::score_view::HorizontalFollow;
use crate::ui_kit;
use std::borrow::Cow;
use std::path::PathBuf;
use tg_model::{PasteOptions, fill_with_rests};

/// Every action reachable from the application menu bar.
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuCommand {
    // File
    New,
    Open,
    OpenRecent(PathBuf),
    Save,
    SaveAs,
    ImportAudio,
    SaveProject,
    Print,
    ExportMidi,
    ExportGp,
    ExportGp5,
    ExportAudio,
    ExportMusicXml,
    ExportSvg,
    ExportAscii,
    ExportLilyPond,
    ExportPdf,
    Quit,

    // Edit
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    PasteSpecial,
    DeleteSelection,
    SelectAllMeasures,
    SetVoice(usize),

    // Song
    SongProperties,
    Tempo,
    TimeSignature,
    KeySignature,
    Repeats,
    Marker,
    ToggleLineBreak,

    // Track
    AddTrack,
    RemoveTrack,
    Lyrics,
    AmpAndTone,
    TrackProperties,

    // Measure
    AddMeasureEnd,
    InsertMeasureBefore,
    RemoveMeasure,
    ClearMeasure,

    // Beat
    InsertRest,
    DeleteNote,
    Chord,
    TypeLyrics,
    BeatText,

    // Player
    PlayPause,
    Stop,
    ToggleMetronome,
    ToggleCountIn,
    LoopSelection,
    StopLooping,
    ToggleSpeedTrainer,
    SetTranspose(i8),
    SelectSynthOutput,
    SelectMidiOutput(String),
    GetSoundFonts,
    ChooseSoundFont,
    ToggleMasterMute,
    AllNotesOff,
    SelectNoMidiInput,
    SelectMidiInput(String),
    MappingAsPlayed,
    BeginMapping(LayoutKind),
    ClearInputLayout,

    // Tools
    Tuner,

    // View
    ToggleNotation,
    ToggleTab,
    ToggleLyrics,
    ToggleChordDiagrams,
    ToggleMultiTrack,
    ToggleHorizontal,
    SetHorizontalFollow(HorizontalFollow),
    ToggleInspector,
    ToggleFretboard,
    ToggleTracks,
    ToggleFollowPlayback,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ToggleDark,

    // Help / App
    Shortcuts,
    CheckUpdates,
    Support,
    About,
}

/// Snapshot of everything a menu bar displays: labels, enablement, checkmarks,
/// and dynamic lists (recent files, MIDI output/input ports).
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuState {
    pub modal_open: bool,
    pub recent: Vec<PathBuf>,

    pub undo_label: String,
    pub can_undo: bool,
    pub redo_label: String,
    pub can_redo: bool,
    pub has_selection: bool,
    pub paste_label: String,
    pub can_paste: bool,
    pub voice: usize,

    pub line_break: bool,
    pub can_remove_track: bool,
    pub can_remove_measure: bool,

    pub metronome: bool,
    pub count_in: bool,
    pub looping: bool,
    pub speed_trainer: bool,
    pub transpose: i8,
    pub soundfont_name: Option<String>,
    pub synth_selected: bool,
    pub midi_outputs: Vec<String>,
    pub selected_midi_output: Option<String>,
    pub master_muted: bool,
    pub midi_inputs: Vec<String>,
    pub selected_midi_input: Option<String>,
    pub input_layout: Option<LayoutKind>,

    pub show_notation: bool,
    pub show_tab: bool,
    pub show_lyrics: bool,
    pub chord_diagrams: bool,
    pub multi_track: bool,
    pub horizontal: bool,
    pub horizontal_follow: HorizontalFollow,
    pub show_inspector: bool,
    pub show_fretboard: bool,
    pub show_tracks: bool,
    pub follow_playback: bool,
    pub dark: bool,
}

/// Encodes a `MenuCommand` into a stable string identifier for native menu items.
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
pub fn command_id(cmd: &MenuCommand) -> String {
    match cmd {
        MenuCommand::New => "file.new".into(),
        MenuCommand::Open => "file.open".into(),
        MenuCommand::Save => "file.save".into(),
        MenuCommand::SaveAs => "file.save_as".into(),
        MenuCommand::ImportAudio => "file.import_audio".into(),
        MenuCommand::SaveProject => "file.save_project".into(),
        MenuCommand::Print => "file.print".into(),
        MenuCommand::ExportMidi => "file.export.mid".into(),
        MenuCommand::ExportGp => "file.export.gp".into(),
        MenuCommand::ExportGp5 => "file.export.gp5".into(),
        MenuCommand::ExportAudio => "file.export.audio".into(),
        MenuCommand::ExportMusicXml => "file.export.musicxml".into(),
        MenuCommand::ExportSvg => "file.export.svg".into(),
        MenuCommand::ExportAscii => "file.export.txt".into(),
        MenuCommand::ExportLilyPond => "file.export.ly".into(),
        MenuCommand::ExportPdf => "file.export.pdf".into(),
        MenuCommand::Quit => "app.quit".into(),

        MenuCommand::Undo => "edit.undo".into(),
        MenuCommand::Redo => "edit.redo".into(),
        MenuCommand::Cut => "edit.cut".into(),
        MenuCommand::Copy => "edit.copy".into(),
        MenuCommand::Paste => "edit.paste".into(),
        MenuCommand::PasteSpecial => "edit.paste_special".into(),
        MenuCommand::DeleteSelection => "edit.delete_selection".into(),
        MenuCommand::SelectAllMeasures => "edit.select_all".into(),
        MenuCommand::SetVoice(0) => "edit.voice.0".into(),
        MenuCommand::SetVoice(_) => "edit.voice.1".into(),

        MenuCommand::SongProperties => "song.properties".into(),
        MenuCommand::Tempo => "song.tempo".into(),
        MenuCommand::TimeSignature => "song.time_sig".into(),
        MenuCommand::KeySignature => "song.key_sig".into(),
        MenuCommand::Repeats => "song.repeats".into(),
        MenuCommand::Marker => "song.marker".into(),
        MenuCommand::ToggleLineBreak => "song.line_break".into(),

        MenuCommand::AddTrack => "track.add".into(),
        MenuCommand::RemoveTrack => "track.remove".into(),
        MenuCommand::Lyrics => "track.lyrics".into(),
        MenuCommand::AmpAndTone => "track.amp".into(),
        MenuCommand::TrackProperties => "track.properties".into(),

        MenuCommand::AddMeasureEnd => "measure.add_end".into(),
        MenuCommand::InsertMeasureBefore => "measure.insert_before".into(),
        MenuCommand::RemoveMeasure => "measure.remove".into(),
        MenuCommand::ClearMeasure => "measure.clear".into(),

        MenuCommand::InsertRest => "beat.insert_rest".into(),
        MenuCommand::DeleteNote => "beat.delete_note".into(),
        MenuCommand::Chord => "beat.chord".into(),
        MenuCommand::TypeLyrics => "beat.type_lyrics".into(),
        MenuCommand::BeatText => "beat.text".into(),

        MenuCommand::PlayPause => "player.play_pause".into(),
        MenuCommand::Stop => "player.stop".into(),
        MenuCommand::ToggleMetronome => "player.metronome".into(),
        MenuCommand::ToggleCountIn => "player.count_in".into(),
        MenuCommand::LoopSelection => "player.loop_selection".into(),
        MenuCommand::StopLooping => "player.stop_looping".into(),
        MenuCommand::ToggleSpeedTrainer => "player.speed_trainer".into(),
        MenuCommand::SetTranspose(n) => format!("player.transpose.{n}"),
        MenuCommand::SelectSynthOutput => "player.out.synth".into(),
        MenuCommand::GetSoundFonts => "player.get_soundfonts".into(),
        MenuCommand::ChooseSoundFont => "player.choose_soundfont".into(),
        MenuCommand::ToggleMasterMute => "player.master_mute".into(),
        MenuCommand::AllNotesOff => "player.panic".into(),
        MenuCommand::SelectNoMidiInput => "player.in.none".into(),
        MenuCommand::MappingAsPlayed => "player.mapping.none".into(),
        MenuCommand::BeginMapping(kind) => {
            let i = LayoutKind::ALL.iter().position(|k| k == kind).unwrap_or(0);
            format!("player.layout.{i}")
        }
        MenuCommand::ClearInputLayout => "player.mapping.clear".into(),

        MenuCommand::Tuner => "tools.tuner".into(),

        MenuCommand::ToggleNotation => "view.notation".into(),
        MenuCommand::ToggleTab => "view.tab".into(),
        MenuCommand::ToggleLyrics => "view.lyrics".into(),
        MenuCommand::ToggleChordDiagrams => "view.chords".into(),
        MenuCommand::ToggleMultiTrack => "view.multi_track".into(),
        MenuCommand::ToggleHorizontal => "view.horizontal".into(),
        MenuCommand::SetHorizontalFollow(mode) => {
            let i = HorizontalFollow::ALL.iter().position(|m| m == mode).unwrap_or(0);
            format!("view.follow.{i}")
        }
        MenuCommand::ToggleInspector => "view.inspector".into(),
        MenuCommand::ToggleFretboard => "view.fretboard".into(),
        MenuCommand::ToggleTracks => "view.tracks".into(),
        MenuCommand::ToggleFollowPlayback => "view.follow_playback".into(),
        MenuCommand::ZoomIn => "view.zoom_in".into(),
        MenuCommand::ZoomOut => "view.zoom_out".into(),
        MenuCommand::ZoomReset => "view.zoom_reset".into(),
        MenuCommand::ToggleDark => "view.dark".into(),

        MenuCommand::Shortcuts => "help.shortcuts".into(),
        MenuCommand::CheckUpdates => "help.updates".into(),
        MenuCommand::Support => "help.support".into(),
        MenuCommand::About => "help.about".into(),

        // Dynamic path/port variants are encoded by index via `decode_command_id`.
        MenuCommand::OpenRecent(_) | MenuCommand::SelectMidiOutput(_) | MenuCommand::SelectMidiInput(_) => String::new(),
    }
}

/// Decodes a native menu item identifier against the current `MenuState`.
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
pub fn decode_command_id(id: &str, state: &MenuState) -> Option<MenuCommand> {
    if let Some(rest) = id.strip_prefix("file.recent.") {
        let i: usize = rest.parse().ok()?;
        return state.recent.get(i).cloned().map(MenuCommand::OpenRecent);
    }
    if let Some(rest) = id.strip_prefix("player.out.") {
        if rest == "synth" {
            return Some(MenuCommand::SelectSynthOutput);
        }
        let i: usize = rest.parse().ok()?;
        return state.midi_outputs.get(i).cloned().map(MenuCommand::SelectMidiOutput);
    }
    if let Some(rest) = id.strip_prefix("player.in.") {
        if rest == "none" {
            return Some(MenuCommand::SelectNoMidiInput);
        }
        let i: usize = rest.parse().ok()?;
        return state.midi_inputs.get(i).cloned().map(MenuCommand::SelectMidiInput);
    }
    if let Some(rest) = id.strip_prefix("player.transpose.") {
        let n: i8 = rest.parse().ok()?;
        return (-12..=12).contains(&n).then_some(MenuCommand::SetTranspose(n));
    }
    if let Some(rest) = id.strip_prefix("player.layout.") {
        let i: usize = rest.parse().ok()?;
        return LayoutKind::ALL.get(i).copied().map(MenuCommand::BeginMapping);
    }
    if let Some(rest) = id.strip_prefix("view.follow.") {
        let i: usize = rest.parse().ok()?;
        return HorizontalFollow::ALL.get(i).copied().map(MenuCommand::SetHorizontalFollow);
    }

    let cmd = match id {
        "file.new" => MenuCommand::New,
        "file.open" => MenuCommand::Open,
        "file.save" => MenuCommand::Save,
        "file.save_as" => MenuCommand::SaveAs,
        "file.import_audio" => MenuCommand::ImportAudio,
        "file.save_project" => MenuCommand::SaveProject,
        "file.print" => MenuCommand::Print,
        "file.export.mid" => MenuCommand::ExportMidi,
        "file.export.gp" => MenuCommand::ExportGp,
        "file.export.gp5" => MenuCommand::ExportGp5,
        "file.export.audio" => MenuCommand::ExportAudio,
        "file.export.musicxml" => MenuCommand::ExportMusicXml,
        "file.export.svg" => MenuCommand::ExportSvg,
        "file.export.txt" => MenuCommand::ExportAscii,
        "file.export.ly" => MenuCommand::ExportLilyPond,
        "file.export.pdf" => MenuCommand::ExportPdf,
        "app.quit" => MenuCommand::Quit,

        "edit.undo" => MenuCommand::Undo,
        "edit.redo" => MenuCommand::Redo,
        "edit.cut" => MenuCommand::Cut,
        "edit.copy" => MenuCommand::Copy,
        "edit.paste" => MenuCommand::Paste,
        "edit.paste_special" => MenuCommand::PasteSpecial,
        "edit.delete_selection" => MenuCommand::DeleteSelection,
        "edit.select_all" => MenuCommand::SelectAllMeasures,
        "edit.voice.0" => MenuCommand::SetVoice(0),
        "edit.voice.1" => MenuCommand::SetVoice(1),

        "song.properties" => MenuCommand::SongProperties,
        "song.tempo" => MenuCommand::Tempo,
        "song.time_sig" => MenuCommand::TimeSignature,
        "song.key_sig" => MenuCommand::KeySignature,
        "song.repeats" => MenuCommand::Repeats,
        "song.marker" => MenuCommand::Marker,
        "song.line_break" => MenuCommand::ToggleLineBreak,

        "track.add" => MenuCommand::AddTrack,
        "track.remove" => MenuCommand::RemoveTrack,
        "track.lyrics" => MenuCommand::Lyrics,
        "track.amp" => MenuCommand::AmpAndTone,
        "track.properties" => MenuCommand::TrackProperties,

        "measure.add_end" => MenuCommand::AddMeasureEnd,
        "measure.insert_before" => MenuCommand::InsertMeasureBefore,
        "measure.remove" => MenuCommand::RemoveMeasure,
        "measure.clear" => MenuCommand::ClearMeasure,

        "beat.insert_rest" => MenuCommand::InsertRest,
        "beat.delete_note" => MenuCommand::DeleteNote,
        "beat.chord" => MenuCommand::Chord,
        "beat.type_lyrics" => MenuCommand::TypeLyrics,
        "beat.text" => MenuCommand::BeatText,

        "player.play_pause" => MenuCommand::PlayPause,
        "player.stop" => MenuCommand::Stop,
        "player.metronome" => MenuCommand::ToggleMetronome,
        "player.count_in" => MenuCommand::ToggleCountIn,
        "player.loop_selection" => MenuCommand::LoopSelection,
        "player.stop_looping" => MenuCommand::StopLooping,
        "player.speed_trainer" => MenuCommand::ToggleSpeedTrainer,
        "player.get_soundfonts" => MenuCommand::GetSoundFonts,
        "player.choose_soundfont" => MenuCommand::ChooseSoundFont,
        "player.master_mute" => MenuCommand::ToggleMasterMute,
        "player.panic" => MenuCommand::AllNotesOff,
        "player.mapping.none" => MenuCommand::MappingAsPlayed,
        "player.mapping.clear" => MenuCommand::ClearInputLayout,

        "tools.tuner" => MenuCommand::Tuner,

        "view.notation" => MenuCommand::ToggleNotation,
        "view.tab" => MenuCommand::ToggleTab,
        "view.lyrics" => MenuCommand::ToggleLyrics,
        "view.chords" => MenuCommand::ToggleChordDiagrams,
        "view.multi_track" => MenuCommand::ToggleMultiTrack,
        "view.horizontal" => MenuCommand::ToggleHorizontal,
        "view.inspector" => MenuCommand::ToggleInspector,
        "view.fretboard" => MenuCommand::ToggleFretboard,
        "view.tracks" => MenuCommand::ToggleTracks,
        "view.follow_playback" => MenuCommand::ToggleFollowPlayback,
        "view.zoom_in" => MenuCommand::ZoomIn,
        "view.zoom_out" => MenuCommand::ZoomOut,
        "view.zoom_reset" => MenuCommand::ZoomReset,
        "view.dark" => MenuCommand::ToggleDark,

        "help.shortcuts" => MenuCommand::Shortcuts,
        "help.updates" => MenuCommand::CheckUpdates,
        "help.support" => MenuCommand::Support,
        "help.about" => MenuCommand::About,
        _ => return None,
    };
    Some(cmd)
}

/// Formats a shortcut hint string for the target platform (macOS uses `⌘` / `⇧⌘`).
pub fn shortcut_label(s: &str) -> Cow<'_, str> {
    if cfg!(target_os = "macos") { Cow::Owned(format_shortcut_macos(s)) } else { Cow::Borrowed(s) }
}

/// Metronome shortcut hint (`Cmd+M` minimizes on macOS, so macOS uses `Ctrl+M`).
pub fn metronome_shortcut() -> &'static str {
    if cfg!(target_os = "macos") { "⌃M" } else { "Ctrl+M" }
}

/// Converts Windows/Linux shortcut strings into macOS keycap notation.
pub fn format_shortcut_macos(s: &str) -> String {
    s.replace("Alt+F4", "⌘Q").replace("Ctrl+Y", "⇧⌘Z").replace("Ctrl+Shift+", "⇧⌘").replace("Ctrl+", "⌘")
}

impl App {
    pub(super) fn is_blocking_modal_open(&self) -> bool {
        self.dialog.is_some()
            || self.confirm.is_some()
            || self.notes.has_modal()
            || self.services.is_modal_open()
            || self.soundfonts.is_open()
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn menu_state(&self, midi_outputs: Vec<String>, midi_inputs: Vec<String>) -> MenuState {
        let m = self.editor.caret.measure;
        let undo_label = self.doc.undo_label().map(|l| format!("Undo {l}")).unwrap_or_else(|| "Undo".into());
        let redo_label = self.doc.redo_label().map(|l| format!("Redo {l}")).unwrap_or_else(|| "Redo".into());
        let paste_label = self.editor.clipboard_summary().map(|s| format!("Paste {s}")).unwrap_or_else(|| "Paste".into());
        let soundfont_name = self.settings.soundfont.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        MenuState {
            modal_open: self.is_blocking_modal_open() || self.sound_offer,
            recent: self.settings.recent.clone(),
            undo_label,
            can_undo: self.doc.can_undo(),
            redo_label,
            can_redo: self.doc.can_redo(),
            has_selection: self.editor.span(&self.doc.song).is_some(),
            paste_label,
            can_paste: self.editor.clipboard.is_some(),
            voice: self.editor.caret.voice,
            line_break: self.doc.song.headers.get(m).is_some_and(|h| h.line_break),
            can_remove_track: self.doc.song.tracks.len() > 1,
            can_remove_measure: self.doc.song.headers.len() > 1,
            metronome: self.playback.metronome,
            count_in: self.playback.count_in,
            looping: self.playback.loop_region.is_some(),
            speed_trainer: self.settings.trainer.enabled,
            transpose: self.playback.transpose,
            soundfont_name,
            synth_selected: self.settings.midi_port.is_none(),
            midi_outputs,
            selected_midi_output: self.settings.midi_port.clone(),
            master_muted: self.settings.master_muted,
            midi_inputs,
            selected_midi_input: self.settings.midi_input.clone(),
            input_layout: self.settings.input_layout,
            show_notation: self.score.show_notation,
            show_tab: self.score.show_tab,
            show_lyrics: self.score.show_lyrics,
            chord_diagrams: self.score.chord_diagrams,
            multi_track: self.score.multi_track,
            horizontal: self.score.horizontal,
            horizontal_follow: self.score.horizontal_follow,
            show_inspector: self.settings.show_inspector,
            show_fretboard: self.settings.show_fretboard,
            show_tracks: self.settings.show_tracks,
            follow_playback: self.score.follow,
            dark: self.settings.dark,
        }
    }

    pub(super) fn execute_menu_command(&mut self, ctx: &egui::Context, cmd: MenuCommand) {
        let always_allowed = matches!(
            cmd,
            MenuCommand::Quit
                | MenuCommand::About
                | MenuCommand::CheckUpdates
                | MenuCommand::Support
                | MenuCommand::Shortcuts
                | MenuCommand::ToggleDark
                | MenuCommand::ZoomIn
                | MenuCommand::ZoomOut
                | MenuCommand::ZoomReset
        );
        if !always_allowed && (self.is_blocking_modal_open() || self.sound_offer) {
            return;
        }
        let m = self.editor.caret.measure;
        let t = self.editor.caret.track;
        match cmd {
            // File
            MenuCommand::New => self.guard_discard(AfterDiscard::New),
            MenuCommand::Open => self.guard_discard(AfterDiscard::Open(None)),
            MenuCommand::OpenRecent(p) => self.guard_discard(AfterDiscard::Open(Some(p))),
            MenuCommand::Save => {
                self.save(false);
            }
            MenuCommand::SaveAs => {
                self.save(true);
            }
            MenuCommand::ImportAudio => self.import_audio_dialog(),
            MenuCommand::SaveProject => self.save_project(),
            MenuCommand::Print | MenuCommand::ExportPdf => self.open_print(),
            MenuCommand::ExportMidi => self.export("mid", "MIDI"),
            MenuCommand::ExportGp => self.export("gp", "Guitar Pro 7/8"),
            MenuCommand::ExportGp5 => self.export("gp5", "Guitar Pro 5"),
            MenuCommand::ExportAudio => self.open_audio_export(),
            MenuCommand::ExportMusicXml => self.export("musicxml", "MusicXML"),
            MenuCommand::ExportSvg => self.export_svg(),
            MenuCommand::ExportAscii => self.export("txt", "ASCII tablature"),
            MenuCommand::ExportLilyPond => self.export("ly", "LilyPond"),
            MenuCommand::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),

            // Edit
            MenuCommand::Undo if self.doc.can_undo() => {
                self.doc.undo();
                self.after_edit();
            }
            MenuCommand::Redo if self.doc.can_redo() => {
                self.doc.redo();
                self.after_edit();
            }
            MenuCommand::Cut if self.editor.span(&self.doc.song).is_some() => self.copy(ctx, true),
            MenuCommand::Copy if self.editor.span(&self.doc.song).is_some() => self.copy(ctx, false),
            MenuCommand::Paste if self.editor.clipboard.is_some() => self.paste(),
            MenuCommand::PasteSpecial if self.editor.clipboard.is_some() => {
                self.dialog = Some(Dialog::PasteSpecial(PasteOptions::default()));
            }
            MenuCommand::DeleteSelection if self.editor.span(&self.doc.song).is_some() => {
                self.editor.delete_selection(&mut self.doc);
            }
            MenuCommand::SelectAllMeasures => self.editor.select_all(&self.doc.song),
            MenuCommand::SetVoice(v) if v < 2 => self.editor.caret.voice = v,
            MenuCommand::Undo
            | MenuCommand::Redo
            | MenuCommand::Cut
            | MenuCommand::Copy
            | MenuCommand::Paste
            | MenuCommand::PasteSpecial
            | MenuCommand::DeleteSelection
            | MenuCommand::SetVoice(_) => {}

            // Song
            MenuCommand::SongProperties => self.dialog = Some(Dialog::SongInfo(self.doc.song.info.clone())),
            MenuCommand::Tempo => {
                let bpm = self.doc.song.headers[m].tempo.quarter_bpm() as f32;
                self.dialog = Some(Dialog::Tempo { measure: m, bpm, to_end: true });
            }
            MenuCommand::TimeSignature => {
                let ts = self.doc.song.headers[m].time_signature;
                self.dialog =
                    Some(Dialog::TimeSignature { measure: m, numerator: ts.numerator, denominator: ts.denominator, to_end: true });
            }
            MenuCommand::KeySignature => {
                let mm = &self.doc.song.tracks[t].measures[m];
                self.dialog = Some(Dialog::KeySignature { measure: m, key: mm.key_signature, clef: mm.clef, to_end: true });
            }
            MenuCommand::Repeats => {
                let h = &self.doc.song.headers[m];
                self.dialog =
                    Some(Dialog::Repeat { measure: m, open: h.repeat_open, close: h.repeat_close, alternatives: h.repeat_alternative });
            }
            MenuCommand::Marker => {
                let mk = self.doc.song.headers[m].marker.clone();
                let (title, color) =
                    mk.map(|k| (k.title, [k.color.r, k.color.g, k.color.b])).unwrap_or_else(|| (String::new(), [220, 30, 30]));
                self.dialog = Some(Dialog::Marker { measure: m, title, color });
            }
            MenuCommand::ToggleLineBreak => {
                let lb = !self.doc.song.headers[m].line_break;
                self.doc.edit_song("Line break", |s| {
                    s.headers[m].line_break = lb;
                    true
                });
            }

            // Track
            MenuCommand::AddTrack => self.add_track(),
            MenuCommand::RemoveTrack if self.doc.song.tracks.len() > 1 => self.remove_track(t),
            MenuCommand::RemoveTrack => {}
            MenuCommand::Lyrics => self.open_lyrics_panel(),
            MenuCommand::AmpAndTone => self.open_amp_window(),
            MenuCommand::TrackProperties => self.open_track_dialog(t),

            // Measure
            MenuCommand::AddMeasureEnd => self.editor.append_measure(&mut self.doc),
            MenuCommand::InsertMeasureBefore => {
                self.doc.edit_song("Insert measure", |s| {
                    s.insert_measure(m);
                    true
                });
                self.after_edit();
            }
            MenuCommand::RemoveMeasure if self.doc.song.headers.len() > 1 => {
                self.doc.edit_song("Remove measure", |s| {
                    s.remove_measure(m);
                    true
                });
                self.after_edit();
            }
            MenuCommand::RemoveMeasure => {}
            MenuCommand::ClearMeasure => {
                self.doc.edit_track("Clear measure", t, |s| {
                    let h = s.headers[m].clone();
                    fill_with_rests(&mut s.tracks[t].measures[m], h.start, h.length());
                    true
                });
                self.after_edit();
            }

            // Beat
            MenuCommand::InsertRest => self.editor.insert_beat(&mut self.doc),
            MenuCommand::DeleteNote => self.editor.delete_note(&mut self.doc),
            MenuCommand::Chord => self.open_chord_editor(),
            MenuCommand::TypeLyrics => self.start_lyric_typing(),
            MenuCommand::BeatText => {
                let text = self.doc.song.beat(self.editor.caret.beat_ref()).and_then(|b| b.text.clone()).unwrap_or_default();
                self.dialog = Some(Dialog::BeatText { text });
            }

            // Player
            MenuCommand::PlayPause => self.toggle_play(),
            MenuCommand::Stop => self.stop(),
            MenuCommand::ToggleMetronome => {
                let met = !self.playback.metronome;
                self.playback.set_metronome(met);
            }
            MenuCommand::ToggleCountIn => self.playback.count_in = !self.playback.count_in,
            MenuCommand::LoopSelection => self.toggle_loop_selection(),
            MenuCommand::StopLooping => self.playback.loop_region = None,
            MenuCommand::ToggleSpeedTrainer => {
                let trainer = !self.settings.trainer.enabled;
                self.settings.trainer.enabled = trainer;
                if trainer && self.playback.loop_region.is_none() {
                    self.playback.loop_region = Some(self.selection_loop_region());
                }
                self.sync_trainer();
                let song = self.doc.song.clone();
                self.playback.restart_trainer(&song);
            }
            MenuCommand::SetTranspose(n) => self.playback.transpose = n.clamp(-12, 12),
            MenuCommand::SelectSynthOutput if self.settings.soundfont.is_some() => {
                self.settings.midi_port = None;
                self.reopen_output();
            }
            MenuCommand::SelectSynthOutput => {}
            MenuCommand::SelectMidiOutput(port) => {
                self.settings.midi_port = Some(port);
                self.reopen_output();
            }
            MenuCommand::GetSoundFonts => self.soundfonts.open(),
            MenuCommand::ChooseSoundFont => {
                self.files.pick_file(
                    crate::file_dialog::Purpose::LoadSoundFont,
                    Some("Choose SoundFont"),
                    &[crate::file_dialog::Filter { name: "SoundFont", extensions: &["sf2"] }],
                    None,
                );
            }
            MenuCommand::ToggleMasterMute => {
                self.settings.master_muted = !self.settings.master_muted;
                self.apply_master_volume();
            }
            MenuCommand::AllNotesOff => self.playback.player.panic(),
            MenuCommand::SelectNoMidiInput => {
                self.settings.midi_input = None;
                let _ = self.midi_in.open(None);
            }
            MenuCommand::SelectMidiInput(port) => {
                self.settings.midi_input = Some(port.clone());
                if let Err(e) = self.midi_in.open(Some(&port)) {
                    self.notify(e, true);
                }
            }
            MenuCommand::MappingAsPlayed => {
                self.settings.input_layout = None;
                self.mapping = None;
                self.armed = None;
            }
            MenuCommand::BeginMapping(kind) => self.begin_mapping(kind),
            MenuCommand::ClearInputLayout if self.settings.input_layout.is_some() => self.clear_input_layout(),
            MenuCommand::ClearInputLayout => {}

            // Tools
            MenuCommand::Tuner => self.toggle_tuner(),

            // View
            MenuCommand::ToggleNotation => self.score.show_notation = !self.score.show_notation,
            MenuCommand::ToggleTab => self.score.show_tab = !self.score.show_tab,
            MenuCommand::ToggleLyrics => self.score.show_lyrics = !self.score.show_lyrics,
            MenuCommand::ToggleChordDiagrams => self.score.chord_diagrams = !self.score.chord_diagrams,
            MenuCommand::ToggleMultiTrack => self.score.multi_track = !self.score.multi_track,
            MenuCommand::ToggleHorizontal => self.score.horizontal = !self.score.horizontal,
            MenuCommand::SetHorizontalFollow(mode) => self.score.horizontal_follow = mode,
            MenuCommand::ToggleInspector => self.settings.show_inspector = !self.settings.show_inspector,
            MenuCommand::ToggleFretboard => self.settings.show_fretboard = !self.settings.show_fretboard,
            MenuCommand::ToggleTracks => self.settings.show_tracks = !self.settings.show_tracks,
            MenuCommand::ToggleFollowPlayback => self.score.follow = !self.score.follow,
            MenuCommand::ZoomIn => self.score.zoom = (self.score.zoom + 0.1).clamp(0.5, 2.5),
            MenuCommand::ZoomOut => self.score.zoom = (self.score.zoom - 0.1).clamp(0.5, 2.5),
            MenuCommand::ZoomReset => self.score.zoom = 1.0,
            MenuCommand::ToggleDark => {
                self.settings.dark = !self.settings.dark;
                ui_kit::set_dark(ctx, self.settings.dark);
            }

            // Help / App
            MenuCommand::Shortcuts => self.dialog = Some(Dialog::Shortcuts),
            MenuCommand::CheckUpdates => self.services.open_updater(),
            MenuCommand::Support => self.services.open_support(),
            MenuCommand::About => self.dialog = Some(Dialog::About),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_state() -> MenuState {
        MenuState {
            modal_open: false,
            recent: vec![PathBuf::from("/songs/a.gp5"), PathBuf::from("/songs/b.gp")],
            undo_label: "Undo".into(),
            can_undo: true,
            redo_label: "Redo".into(),
            can_redo: false,
            has_selection: true,
            paste_label: "Paste".into(),
            can_paste: true,
            voice: 0,
            line_break: false,
            can_remove_track: true,
            can_remove_measure: true,
            metronome: false,
            count_in: false,
            looping: false,
            speed_trainer: false,
            transpose: 0,
            soundfont_name: Some("GeneralUser.sf2".into()),
            synth_selected: true,
            midi_outputs: vec!["IAC Driver".into()],
            selected_midi_output: None,
            master_muted: false,
            midi_inputs: vec!["Keystation".into()],
            selected_midi_input: None,
            input_layout: None,
            show_notation: true,
            show_tab: true,
            show_lyrics: true,
            chord_diagrams: false,
            multi_track: false,
            horizontal: false,
            horizontal_follow: HorizontalFollow::Center,
            show_inspector: true,
            show_fretboard: true,
            show_tracks: true,
            follow_playback: true,
            dark: false,
        }
    }

    #[test]
    fn static_and_dynamic_ids_roundtrip() {
        let state = sample_state();
        let all = [
            MenuCommand::New,
            MenuCommand::Open,
            MenuCommand::Save,
            MenuCommand::SaveAs,
            MenuCommand::ImportAudio,
            MenuCommand::SaveProject,
            MenuCommand::Print,
            MenuCommand::ExportMidi,
            MenuCommand::ExportGp,
            MenuCommand::ExportGp5,
            MenuCommand::ExportAudio,
            MenuCommand::ExportMusicXml,
            MenuCommand::ExportSvg,
            MenuCommand::ExportAscii,
            MenuCommand::ExportLilyPond,
            MenuCommand::ExportPdf,
            MenuCommand::Quit,
            MenuCommand::Undo,
            MenuCommand::Redo,
            MenuCommand::Cut,
            MenuCommand::Copy,
            MenuCommand::Paste,
            MenuCommand::PasteSpecial,
            MenuCommand::DeleteSelection,
            MenuCommand::SelectAllMeasures,
            MenuCommand::SetVoice(0),
            MenuCommand::SetVoice(1),
            MenuCommand::SongProperties,
            MenuCommand::Tempo,
            MenuCommand::TimeSignature,
            MenuCommand::KeySignature,
            MenuCommand::Repeats,
            MenuCommand::Marker,
            MenuCommand::ToggleLineBreak,
            MenuCommand::AddTrack,
            MenuCommand::RemoveTrack,
            MenuCommand::Lyrics,
            MenuCommand::AmpAndTone,
            MenuCommand::TrackProperties,
            MenuCommand::AddMeasureEnd,
            MenuCommand::InsertMeasureBefore,
            MenuCommand::RemoveMeasure,
            MenuCommand::ClearMeasure,
            MenuCommand::InsertRest,
            MenuCommand::DeleteNote,
            MenuCommand::Chord,
            MenuCommand::TypeLyrics,
            MenuCommand::BeatText,
            MenuCommand::PlayPause,
            MenuCommand::Stop,
            MenuCommand::ToggleMetronome,
            MenuCommand::ToggleCountIn,
            MenuCommand::LoopSelection,
            MenuCommand::StopLooping,
            MenuCommand::ToggleSpeedTrainer,
            MenuCommand::SetTranspose(-3),
            MenuCommand::SetTranspose(12),
            MenuCommand::SelectSynthOutput,
            MenuCommand::GetSoundFonts,
            MenuCommand::ChooseSoundFont,
            MenuCommand::ToggleMasterMute,
            MenuCommand::AllNotesOff,
            MenuCommand::SelectNoMidiInput,
            MenuCommand::MappingAsPlayed,
            MenuCommand::BeginMapping(LayoutKind::Keyboard),
            MenuCommand::BeginMapping(LayoutKind::Guitar),
            MenuCommand::BeginMapping(LayoutKind::Drums),
            MenuCommand::ClearInputLayout,
            MenuCommand::Tuner,
            MenuCommand::ToggleNotation,
            MenuCommand::ToggleTab,
            MenuCommand::ToggleLyrics,
            MenuCommand::ToggleChordDiagrams,
            MenuCommand::ToggleMultiTrack,
            MenuCommand::ToggleHorizontal,
            MenuCommand::SetHorizontalFollow(HorizontalFollow::Center),
            MenuCommand::SetHorizontalFollow(HorizontalFollow::Left),
            MenuCommand::ToggleInspector,
            MenuCommand::ToggleFretboard,
            MenuCommand::ToggleTracks,
            MenuCommand::ToggleFollowPlayback,
            MenuCommand::ZoomIn,
            MenuCommand::ZoomOut,
            MenuCommand::ZoomReset,
            MenuCommand::ToggleDark,
            MenuCommand::Shortcuts,
            MenuCommand::CheckUpdates,
            MenuCommand::Support,
            MenuCommand::About,
        ];
        for cmd in all {
            let id = command_id(&cmd);
            assert_eq!(decode_command_id(&id, &state), Some(cmd), "failed roundtrip for {id}");
        }

        assert_eq!(decode_command_id("file.recent.1", &state), Some(MenuCommand::OpenRecent(PathBuf::from("/songs/b.gp"))));
        assert_eq!(decode_command_id("file.recent.9", &state), None);
        assert_eq!(decode_command_id("player.out.0", &state), Some(MenuCommand::SelectMidiOutput("IAC Driver".into())));
        assert_eq!(decode_command_id("player.out.5", &state), None);
        assert_eq!(decode_command_id("player.in.0", &state), Some(MenuCommand::SelectMidiInput("Keystation".into())));
        assert_eq!(decode_command_id("player.in.5", &state), None);
        assert_eq!(decode_command_id("player.transpose.13", &state), None);
        assert_eq!(decode_command_id("player.layout.9", &state), None);
        assert_eq!(decode_command_id("view.follow.9", &state), None);
        assert_eq!(decode_command_id("unknown.id", &state), None);
    }

    #[test]
    fn macos_shortcut_formatting() {
        assert_eq!(format_shortcut_macos("Ctrl+S"), "⌘S");
        assert_eq!(format_shortcut_macos("Ctrl+Shift+V"), "⇧⌘V");
        assert_eq!(format_shortcut_macos("Ctrl+Y"), "⇧⌘Z");
        assert_eq!(format_shortcut_macos("Alt+F4"), "⌘Q");
        assert_eq!(format_shortcut_macos("Ctrl+1 / Ctrl+2"), "⌘1 / ⌘2");
        assert_eq!(format_shortcut_macos("Space"), "Space");
    }
}
