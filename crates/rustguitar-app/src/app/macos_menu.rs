//! Native macOS menu bar built with `muda` (AppKit `NSMenu`).
//!
//! Dispatches every click through `menu_model::MenuCommand`, keeping all
//! labels, enablement, checkmarks, and dynamic submenus synchronized with
//! `App::menu_state`. Standard edit shortcuts (`Cmd+Z/X/C/V/A`, `Delete`)
//! and single-key editor shortcuts are intentionally NOT registered as
//! `NSMenuItem` accelerators so `egui-winit` continues handling them in both
//! the score and text fields.

use super::App;
use super::menu_model::{MenuCommand, MenuState, command_id, decode_command_id};
use crate::midi_map::LayoutKind;
use crate::score_view::HorizontalFollow;
use muda::accelerator::{Accelerator, CMD_OR_CTRL, Code, Modifiers};
use muda::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PORT_REFRESH_INTERVAL: Duration = Duration::from_secs(2);

struct MenuHandles {
    undo: MenuItem,
    redo: MenuItem,
    cut: MenuItem,
    copy: MenuItem,
    paste: MenuItem,
    paste_special: MenuItem,
    delete_selection: MenuItem,
    voice_0: CheckMenuItem,
    voice_1: CheckMenuItem,
    line_break: CheckMenuItem,
    remove_track: MenuItem,
    remove_measure: MenuItem,
    metronome: CheckMenuItem,
    count_in: CheckMenuItem,
    stop_looping: MenuItem,
    speed_trainer: CheckMenuItem,
    master_mute: CheckMenuItem,
    mapping_none: CheckMenuItem,
    mapping_layouts: Vec<(LayoutKind, CheckMenuItem)>,
    clear_mapping: MenuItem,
    show_notation: CheckMenuItem,
    show_tab: CheckMenuItem,
    show_lyrics: CheckMenuItem,
    chord_diagrams: CheckMenuItem,
    multi_track: CheckMenuItem,
    horizontal: CheckMenuItem,
    follow_items: Vec<(HorizontalFollow, CheckMenuItem)>,
    show_inspector: CheckMenuItem,
    show_fretboard: CheckMenuItem,
    show_tracks: CheckMenuItem,
    follow_playback: CheckMenuItem,
    dark: CheckMenuItem,
    transpose_items: Vec<(i8, CheckMenuItem)>,

    recent_menu: Submenu,
    output_menu: Submenu,
    input_menu: Submenu,
    follow_menu: Submenu,

    /// Items that are disabled while a blocking modal dialog is open.
    modal_gated: Vec<MenuItem>,
}

pub(super) struct MacMenu {
    /// Kept alive for the lifetime of the app so AppKit retains the menu bar.
    _menu: Menu,
    handles: MenuHandles,
    last_state: MenuState,
    midi_outputs: Vec<String>,
    midi_inputs: Vec<String>,
    last_port_scan: Instant,
    pending: Arc<Mutex<Vec<String>>>,
}

impl Drop for MacMenu {
    fn drop(&mut self) {
        MenuEvent::set_event_handler(None);
    }
}

/// `muda` strips single `&` as Windows-style mnemonics on all platforms, including macOS.
fn escape_mnemonic(s: &str) -> String {
    s.replace('&', "&&")
}

fn cmd_item(cmd: MenuCommand, label: &str, enabled: bool, accel: Option<Accelerator>) -> MenuItem {
    MenuItem::with_id(command_id(&cmd), escape_mnemonic(label), enabled, accel)
}

fn cmd_check(cmd: MenuCommand, label: &str, enabled: bool, checked: bool, accel: Option<Accelerator>) -> CheckMenuItem {
    CheckMenuItem::with_id(command_id(&cmd), escape_mnemonic(label), enabled, checked, accel)
}

fn accel(mods: Modifiers, code: Code) -> Option<Accelerator> {
    Some(Accelerator::new(mods, code))
}

fn clear_submenu(menu: &Submenu) {
    while menu.remove_at(0).is_some() {}
}

fn app_name() -> &'static str {
    crate::build_info::NAME
}

impl MacMenu {
    /// Creates and installs the native macOS menu bar on `NSApp`.
    /// Call from `App::new` (after winit creates its default menu bar).
    pub(super) fn install(ctx: &egui::Context, initial: MenuState) -> Result<Self, String> {
        let menu = Menu::new();
        let mut modal_gated = Vec::new();
        let track_gated = |item: &MenuItem, list: &mut Vec<MenuItem>| {
            list.push(item.clone());
        };

        // App menu (first submenu on macOS is always the application menu).
        let about = cmd_item(MenuCommand::About, &format!("About {}", app_name()), true, None);
        let check_updates = cmd_item(MenuCommand::CheckUpdates, "Check for Updates…", true, None);
        let support = cmd_item(MenuCommand::Support, &format!("Support {}…", app_name()), true, None);
        let quit = cmd_item(MenuCommand::Quit, &format!("Quit {}", app_name()), true, accel(CMD_OR_CTRL, Code::KeyQ));
        let app_menu = Submenu::new(app_name(), true);
        app_menu
            .append_items(&[
                &about,
                &PredefinedMenuItem::separator(),
                &check_updates,
                &support,
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::services(None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::hide(None),
                &PredefinedMenuItem::hide_others(None),
                &PredefinedMenuItem::show_all(None),
                &PredefinedMenuItem::separator(),
                &quit,
            ])
            .map_err(|e| e.to_string())?;

        // File menu.
        let file_new = cmd_item(MenuCommand::New, "New", true, accel(CMD_OR_CTRL, Code::KeyN));
        let file_open = cmd_item(MenuCommand::Open, "Open…", true, accel(CMD_OR_CTRL, Code::KeyO));
        let recent_menu = Submenu::new("Open Recent", true);
        let file_save = cmd_item(MenuCommand::Save, "Save", true, accel(CMD_OR_CTRL, Code::KeyS));
        let file_save_as = cmd_item(MenuCommand::SaveAs, "Save As…", true, accel(CMD_OR_CTRL | Modifiers::SHIFT, Code::KeyS));
        let file_import_audio = cmd_item(MenuCommand::ImportAudio, "Import Audio Track…", true, None);
        let file_save_project = cmd_item(MenuCommand::SaveProject, "Save Project…", true, None);
        let file_print = cmd_item(MenuCommand::Print, "Print…", true, accel(CMD_OR_CTRL, Code::KeyP));
        let exp_mid = cmd_item(MenuCommand::ExportMidi, "MIDI (.mid)", true, None);
        let exp_gp = cmd_item(MenuCommand::ExportGp, "Guitar Pro 7/8 (.gp)", true, None);
        let exp_gp5 = cmd_item(MenuCommand::ExportGp5, "Guitar Pro 5 (.gp5)", true, None);
        let exp_audio = cmd_item(MenuCommand::ExportAudio, "Audio: Stems and Mix (WAV, FLAC)…", true, None);
        let exp_xml = cmd_item(MenuCommand::ExportMusicXml, "MusicXML (.musicxml)", true, None);
        let exp_svg = cmd_item(MenuCommand::ExportSvg, "SVG (.svg)…", true, None);
        let exp_txt = cmd_item(MenuCommand::ExportAscii, "ASCII Tablature (.txt)", true, None);
        let exp_ly = cmd_item(MenuCommand::ExportLilyPond, "LilyPond (.ly)", true, None);
        let exp_pdf = cmd_item(MenuCommand::ExportPdf, "PDF…", true, None);
        for i in [
            &file_new,
            &file_open,
            &file_save,
            &file_save_as,
            &file_import_audio,
            &file_save_project,
            &file_print,
            &exp_mid,
            &exp_gp,
            &exp_gp5,
            &exp_audio,
            &exp_xml,
            &exp_svg,
            &exp_txt,
            &exp_ly,
            &exp_pdf,
        ] {
            track_gated(i, &mut modal_gated);
        }
        let export_menu = Submenu::new("Export", true);
        export_menu
            .append_items(&[&exp_mid, &exp_gp, &exp_gp5, &exp_audio, &exp_xml, &exp_svg, &exp_txt, &exp_ly, &exp_pdf])
            .map_err(|e| e.to_string())?;
        let file_menu = Submenu::new("File", true);
        file_menu
            .append_items(&[
                &file_new,
                &file_open,
                &recent_menu,
                &PredefinedMenuItem::separator(),
                &file_save,
                &file_save_as,
                &file_import_audio,
                &file_save_project,
                &PredefinedMenuItem::separator(),
                &file_print,
                &export_menu,
            ])
            .map_err(|e| e.to_string())?;

        // Edit menu.
        // Undo, Redo, Cut, Copy, Paste, Delete Selection, and Select All deliberately omit
        // `muda` accelerators so Cmd+Z/X/C/V/A and Delete keep reaching egui-winit inside
        // text fields as well as the score.
        let undo = cmd_item(MenuCommand::Undo, &initial.undo_label, initial.can_undo, None);
        let redo = cmd_item(MenuCommand::Redo, &initial.redo_label, initial.can_redo, None);
        let cut = cmd_item(MenuCommand::Cut, "Cut", initial.has_selection, None);
        let copy = cmd_item(MenuCommand::Copy, "Copy", initial.has_selection, None);
        let paste = cmd_item(MenuCommand::Paste, &initial.paste_label, initial.can_paste, None);
        let paste_special =
            cmd_item(MenuCommand::PasteSpecial, "Paste Special…", initial.can_paste, accel(CMD_OR_CTRL | Modifiers::SHIFT, Code::KeyV));
        let delete_selection = cmd_item(MenuCommand::DeleteSelection, "Delete Selection", initial.has_selection, None);
        let select_all = cmd_item(MenuCommand::SelectAllMeasures, "Select All Measures", true, None);
        let voice_0 = cmd_check(MenuCommand::SetVoice(0), "Voice 1", true, initial.voice == 0, None);
        let voice_1 = cmd_check(MenuCommand::SetVoice(1), "Voice 2", true, initial.voice == 1, None);
        track_gated(&select_all, &mut modal_gated);
        let edit_menu = Submenu::new("Edit", true);
        edit_menu
            .append_items(&[
                &undo,
                &redo,
                &PredefinedMenuItem::separator(),
                &cut,
                &copy,
                &paste,
                &paste_special,
                &delete_selection,
                &select_all,
                &PredefinedMenuItem::separator(),
                &voice_0,
                &voice_1,
            ])
            .map_err(|e| e.to_string())?;

        // Song menu.
        let song_props = cmd_item(MenuCommand::SongProperties, "Song Properties…", true, None);
        let song_tempo = cmd_item(MenuCommand::Tempo, "Tempo…", true, None);
        let song_ts = cmd_item(MenuCommand::TimeSignature, "Time Signature…", true, None);
        let song_key = cmd_item(MenuCommand::KeySignature, "Key Signature / Clef…", true, None);
        let song_repeats = cmd_item(MenuCommand::Repeats, "Repeats / Endings…", true, None);
        let song_marker = cmd_item(MenuCommand::Marker, "Marker…", true, None);
        let line_break = cmd_check(MenuCommand::ToggleLineBreak, "Line Break After This Measure", true, initial.line_break, None);
        for i in [&song_props, &song_tempo, &song_ts, &song_key, &song_repeats, &song_marker] {
            track_gated(i, &mut modal_gated);
        }
        let song_menu = Submenu::new("Song", true);
        song_menu
            .append_items(&[
                &song_props,
                &PredefinedMenuItem::separator(),
                &song_tempo,
                &song_ts,
                &song_key,
                &song_repeats,
                &song_marker,
                &line_break,
            ])
            .map_err(|e| e.to_string())?;

        // Track menu.
        let add_track = cmd_item(MenuCommand::AddTrack, "Add Track", true, None);
        let remove_track = cmd_item(MenuCommand::RemoveTrack, "Remove Track", initial.can_remove_track, None);
        let lyrics = cmd_item(MenuCommand::Lyrics, "Lyrics…", true, None);
        let amp = cmd_item(MenuCommand::AmpAndTone, "Amp & Tone…", true, None);
        let track_props = cmd_item(MenuCommand::TrackProperties, "Properties / Tuning…", true, None);
        for i in [&add_track, &lyrics, &amp, &track_props] {
            track_gated(i, &mut modal_gated);
        }
        let track_menu = Submenu::new("Track", true);
        track_menu
            .append_items(&[&add_track, &remove_track, &PredefinedMenuItem::separator(), &lyrics, &amp, &track_props])
            .map_err(|e| e.to_string())?;

        // Measure menu.
        let add_measure = cmd_item(MenuCommand::AddMeasureEnd, "Add Measure at End", true, None);
        let insert_measure = cmd_item(MenuCommand::InsertMeasureBefore, "Insert Measure Before", true, None);
        let remove_measure = cmd_item(MenuCommand::RemoveMeasure, "Remove Measure", initial.can_remove_measure, None);
        let clear_measure = cmd_item(MenuCommand::ClearMeasure, "Clear Measure (This Track)", true, None);
        for i in [&add_measure, &insert_measure, &clear_measure] {
            track_gated(i, &mut modal_gated);
        }
        let measure_menu = Submenu::new("Measure", true);
        measure_menu
            .append_items(&[&add_measure, &insert_measure, &remove_measure, &PredefinedMenuItem::separator(), &clear_measure])
            .map_err(|e| e.to_string())?;

        // Beat menu.
        let insert_rest = cmd_item(MenuCommand::InsertRest, "Insert Rest", true, None);
        let delete_note = cmd_item(MenuCommand::DeleteNote, "Delete Note / Beat", true, None);
        let chord = cmd_item(MenuCommand::Chord, "Chord…", true, None);
        let type_lyrics = cmd_item(MenuCommand::TypeLyrics, "Type Lyrics", true, None);
        let beat_text = cmd_item(MenuCommand::BeatText, "Text…", true, None);
        for i in [&insert_rest, &delete_note, &chord, &type_lyrics, &beat_text] {
            track_gated(i, &mut modal_gated);
        }
        let beat_menu = Submenu::new("Beat", true);
        beat_menu
            .append_items(&[&insert_rest, &delete_note, &PredefinedMenuItem::separator(), &chord, &type_lyrics, &beat_text])
            .map_err(|e| e.to_string())?;

        // Player menu.
        let play_pause = cmd_item(MenuCommand::PlayPause, "Play / Pause", true, None);
        let stop = cmd_item(MenuCommand::Stop, "Stop", true, None);
        let metronome = cmd_check(MenuCommand::ToggleMetronome, "Metronome", true, initial.metronome, None);
        let count_in = cmd_check(MenuCommand::ToggleCountIn, "Count-in", true, initial.count_in, None);
        let loop_sel = cmd_item(MenuCommand::LoopSelection, "Loop Selection", true, accel(CMD_OR_CTRL, Code::KeyL));
        let stop_looping = cmd_item(MenuCommand::StopLooping, "Stop Looping", initial.looping, None);
        let speed_trainer = cmd_check(MenuCommand::ToggleSpeedTrainer, "Speed Trainer", true, initial.speed_trainer, None);
        let transpose_menu = Submenu::new("Transpose", true);
        let mut transpose_items = Vec::new();
        for semitones in (-12..=12i8).rev() {
            let label = match semitones {
                0 => "0 (Original)".to_string(),
                n if n > 0 => format!("+{n} semitones"),
                n => format!("{n} semitones"),
            };
            let item = cmd_check(MenuCommand::SetTranspose(semitones), &label, true, initial.transpose == semitones, None);
            transpose_menu.append(&item).map_err(|e| e.to_string())?;
            transpose_items.push((semitones, item));
        }
        let output_menu = Submenu::new("Output", true);
        let get_sf = cmd_item(MenuCommand::GetSoundFonts, "Get SoundFonts…", true, None);
        let choose_sf = cmd_item(MenuCommand::ChooseSoundFont, "Choose SoundFont…", true, None);
        let master_mute = cmd_check(MenuCommand::ToggleMasterMute, "Mute App", true, initial.master_muted, None);
        let panic = cmd_item(MenuCommand::AllNotesOff, "All Notes Off (Panic)", true, None);
        let player_amp = cmd_item(MenuCommand::AmpAndTone, "Amp & Tone…", true, None);
        let input_menu = Submenu::new("MIDI Input", true);
        let mapping_menu = Submenu::new("MIDI Mapping", true);
        let mapping_none = cmd_check(MenuCommand::MappingAsPlayed, "As Played", true, initial.input_layout.is_none(), None);
        mapping_menu.append(&mapping_none).map_err(|e| e.to_string())?;
        let mut mapping_layouts = Vec::new();
        for kind in LayoutKind::ALL {
            let item = cmd_check(MenuCommand::BeginMapping(kind), kind.label(), true, initial.input_layout == Some(kind), None);
            mapping_menu.append(&item).map_err(|e| e.to_string())?;
            mapping_layouts.push((kind, item));
        }
        let clear_mapping = cmd_item(MenuCommand::ClearInputLayout, "Clear Map", initial.input_layout.is_some(), None);
        mapping_menu.append_items(&[&PredefinedMenuItem::separator(), &clear_mapping]).map_err(|e| e.to_string())?;
        for i in [&play_pause, &stop, &loop_sel, &get_sf, &choose_sf, &panic, &player_amp] {
            track_gated(i, &mut modal_gated);
        }
        let player_menu = Submenu::new("Player", true);
        player_menu
            .append_items(&[
                &play_pause,
                &stop,
                &PredefinedMenuItem::separator(),
                &metronome,
                &count_in,
                &loop_sel,
                &stop_looping,
                &speed_trainer,
                &transpose_menu,
                &PredefinedMenuItem::separator(),
                &output_menu,
                &get_sf,
                &choose_sf,
                &master_mute,
                &panic,
                &player_amp,
                &PredefinedMenuItem::separator(),
                &input_menu,
                &mapping_menu,
            ])
            .map_err(|e| e.to_string())?;

        // Tools menu.
        let tuner = cmd_item(MenuCommand::Tuner, "Tuner…", true, accel(CMD_OR_CTRL, Code::KeyT));
        let tools_chord = cmd_item(MenuCommand::Chord, "Chord Editor…", true, None);
        let tools_lyrics = cmd_item(MenuCommand::Lyrics, "Lyrics…", true, None);
        for i in [&tuner, &tools_chord, &tools_lyrics] {
            track_gated(i, &mut modal_gated);
        }
        let tools_menu = Submenu::new("Tools", true);
        tools_menu.append_items(&[&tuner, &tools_chord, &tools_lyrics]).map_err(|e| e.to_string())?;

        // View menu.
        let show_notation = cmd_check(MenuCommand::ToggleNotation, "Standard Notation", true, initial.show_notation, None);
        let show_tab = cmd_check(MenuCommand::ToggleTab, "Tablature", true, initial.show_tab, None);
        let show_lyrics = cmd_check(MenuCommand::ToggleLyrics, "Lyrics", true, initial.show_lyrics, None);
        let chord_diagrams = cmd_check(MenuCommand::ToggleChordDiagrams, "Chord Diagrams", true, initial.chord_diagrams, None);
        let multi_track = cmd_check(MenuCommand::ToggleMultiTrack, "All Tracks (Multi-track)", true, initial.multi_track, None);
        let horizontal = cmd_check(MenuCommand::ToggleHorizontal, "Horizontal Scrolling (One Line)", true, initial.horizontal, None);
        let follow_menu = Submenu::new("While Playing", initial.horizontal);
        let mut follow_items = Vec::new();
        for mode in HorizontalFollow::ALL {
            let item = cmd_check(MenuCommand::SetHorizontalFollow(mode), mode.label(), true, initial.horizontal_follow == mode, None);
            follow_menu.append(&item).map_err(|e| e.to_string())?;
            follow_items.push((mode, item));
        }
        let show_inspector = cmd_check(MenuCommand::ToggleInspector, "Edit Panel", true, initial.show_inspector, None);
        let show_fretboard = cmd_check(MenuCommand::ToggleFretboard, "Instrument Panel", true, initial.show_fretboard, None);
        let show_tracks = cmd_check(MenuCommand::ToggleTracks, "Tracks Panel", true, initial.show_tracks, None);
        let follow_playback = cmd_check(MenuCommand::ToggleFollowPlayback, "Follow Playback", true, initial.follow_playback, None);
        let zoom_in = cmd_item(MenuCommand::ZoomIn, "Zoom In", true, accel(CMD_OR_CTRL, Code::Equal));
        let zoom_out = cmd_item(MenuCommand::ZoomOut, "Zoom Out", true, accel(CMD_OR_CTRL, Code::Minus));
        let zoom_reset = cmd_item(MenuCommand::ZoomReset, "Actual Size", true, accel(CMD_OR_CTRL, Code::Digit0));
        let dark = cmd_check(MenuCommand::ToggleDark, "Dark Mode", true, initial.dark, None);
        let view_menu = Submenu::new("View", true);
        view_menu
            .append_items(&[
                &show_notation,
                &show_tab,
                &show_lyrics,
                &chord_diagrams,
                &multi_track,
                &horizontal,
                &follow_menu,
                &PredefinedMenuItem::separator(),
                &show_inspector,
                &show_fretboard,
                &show_tracks,
                &follow_playback,
                &PredefinedMenuItem::separator(),
                &zoom_in,
                &zoom_out,
                &zoom_reset,
                &PredefinedMenuItem::separator(),
                &dark,
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::fullscreen(None),
            ])
            .map_err(|e| e.to_string())?;

        // Window menu (standard macOS).
        let window_menu = Submenu::new("Window", true);
        window_menu
            .append_items(&[
                &PredefinedMenuItem::close_window(None),
                &PredefinedMenuItem::minimize(None),
                &PredefinedMenuItem::zoom(None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::bring_all_to_front(None),
            ])
            .map_err(|e| e.to_string())?;

        // Help menu (standard macOS).
        let shortcuts = cmd_item(MenuCommand::Shortcuts, "Keyboard Shortcuts", true, None);
        let help_updates = cmd_item(MenuCommand::CheckUpdates, "Check for Updates…", true, None);
        let help_support = cmd_item(MenuCommand::Support, &format!("Support {}…", app_name()), true, None);
        let help_menu = Submenu::new("Help", true);
        help_menu.append_items(&[&shortcuts, &PredefinedMenuItem::separator(), &help_updates, &help_support]).map_err(|e| e.to_string())?;

        menu.append_items(&[
            &app_menu,
            &file_menu,
            &edit_menu,
            &song_menu,
            &track_menu,
            &measure_menu,
            &beat_menu,
            &player_menu,
            &tools_menu,
            &view_menu,
            &window_menu,
            &help_menu,
        ])
        .map_err(|e| e.to_string())?;

        // Install before calling `set_as_*_menu_for_nsapp` as required by `muda`.
        menu.init_for_nsapp();
        window_menu.set_as_windows_menu_for_nsapp();
        help_menu.set_as_help_menu_for_nsapp();

        let pending = Arc::new(Mutex::new(Vec::new()));
        let queue = Arc::clone(&pending);
        let wake = ctx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |ev| {
            if let Ok(mut q) = queue.lock() {
                q.push(ev.id.0);
            }
            wake.request_repaint();
        })));

        let handles = MenuHandles {
            undo,
            redo,
            cut,
            copy,
            paste,
            paste_special,
            delete_selection,
            voice_0,
            voice_1,
            line_break,
            remove_track,
            remove_measure,
            metronome,
            count_in,
            stop_looping,
            speed_trainer,
            master_mute,
            mapping_none,
            mapping_layouts,
            clear_mapping,
            show_notation,
            show_tab,
            show_lyrics,
            chord_diagrams,
            multi_track,
            horizontal,
            follow_items,
            show_inspector,
            show_fretboard,
            show_tracks,
            follow_playback,
            dark,
            transpose_items,
            recent_menu,
            output_menu,
            input_menu,
            follow_menu,
            modal_gated,
        };
        let mut this = MacMenu {
            _menu: menu,
            handles,
            midi_outputs: initial.midi_outputs.clone(),
            midi_inputs: initial.midi_inputs.clone(),
            last_state: initial,
            last_port_scan: Instant::now(),
            pending,
        };
        let initial_state = this.last_state.clone();
        this.sync(&initial_state, true);
        Ok(this)
    }

    pub(super) fn drain_events(&mut self) -> Vec<String> {
        self.pending.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
    }

    pub(super) fn decode(&self, id: &str) -> Option<MenuCommand> {
        decode_command_id(id, &self.last_state)
    }

    pub(super) fn ports(&mut self) -> (Vec<String>, Vec<String>) {
        if self.last_port_scan.elapsed() >= PORT_REFRESH_INTERVAL {
            self.midi_outputs = tg_player::list_ports();
            self.midi_inputs = crate::midi_in::MidiIn::ports();
            self.last_port_scan = Instant::now();
        }
        (self.midi_outputs.clone(), self.midi_inputs.clone())
    }

    /// Synchronizes native menu labels, enablement, checkmarks, and dynamic submenus.
    /// Pass `force = true` after handling any menu event so `muda`'s auto-toggled
    /// `CheckMenuItem` state never desyncs on radio items or modal-gated clicks.
    pub(super) fn sync(&mut self, state: &MenuState, force: bool) {
        if !force && *state == self.last_state {
            return;
        }
        let h = &self.handles;
        let active = !state.modal_open;

        for item in &h.modal_gated {
            item.set_enabled(active);
        }
        h.undo.set_text(escape_mnemonic(&state.undo_label));
        h.undo.set_enabled(active && state.can_undo);
        h.redo.set_text(escape_mnemonic(&state.redo_label));
        h.redo.set_enabled(active && state.can_redo);
        h.cut.set_enabled(active && state.has_selection);
        h.copy.set_enabled(active && state.has_selection);
        h.paste.set_text(escape_mnemonic(&state.paste_label));
        h.paste.set_enabled(active && state.can_paste);
        h.paste_special.set_enabled(active && state.can_paste);
        h.delete_selection.set_enabled(active && state.has_selection);

        h.voice_0.set_enabled(active);
        h.voice_0.set_checked(state.voice == 0);
        h.voice_1.set_enabled(active);
        h.voice_1.set_checked(state.voice == 1);

        h.line_break.set_enabled(active);
        h.line_break.set_checked(state.line_break);
        h.remove_track.set_enabled(active && state.can_remove_track);
        h.remove_measure.set_enabled(active && state.can_remove_measure);

        h.metronome.set_enabled(active);
        h.metronome.set_checked(state.metronome);
        h.count_in.set_enabled(active);
        h.count_in.set_checked(state.count_in);
        h.stop_looping.set_enabled(active && state.looping);
        h.speed_trainer.set_enabled(active);
        h.speed_trainer.set_checked(state.speed_trainer);
        for (semitones, item) in &h.transpose_items {
            item.set_enabled(active);
            item.set_checked(state.transpose == *semitones);
        }
        h.master_mute.set_enabled(active);
        h.master_mute.set_checked(state.master_muted);

        h.mapping_none.set_enabled(active);
        h.mapping_none.set_checked(state.input_layout.is_none());
        for (kind, item) in &h.mapping_layouts {
            item.set_enabled(active);
            item.set_checked(state.input_layout == Some(*kind));
        }
        h.clear_mapping.set_enabled(active && state.input_layout.is_some());

        h.show_notation.set_enabled(active);
        h.show_notation.set_checked(state.show_notation);
        h.show_tab.set_enabled(active);
        h.show_tab.set_checked(state.show_tab);
        h.show_lyrics.set_enabled(active);
        h.show_lyrics.set_checked(state.show_lyrics);
        h.chord_diagrams.set_enabled(active);
        h.chord_diagrams.set_checked(state.chord_diagrams);
        h.multi_track.set_enabled(active);
        h.multi_track.set_checked(state.multi_track);
        h.horizontal.set_enabled(active);
        h.horizontal.set_checked(state.horizontal);
        h.follow_menu.set_enabled(active && state.horizontal);
        for (mode, item) in &h.follow_items {
            item.set_enabled(active && state.horizontal);
            item.set_checked(state.horizontal_follow == *mode);
        }
        h.show_inspector.set_enabled(active);
        h.show_inspector.set_checked(state.show_inspector);
        h.show_fretboard.set_enabled(active);
        h.show_fretboard.set_checked(state.show_fretboard);
        h.show_tracks.set_enabled(active);
        h.show_tracks.set_checked(state.show_tracks);
        h.follow_playback.set_enabled(active);
        h.follow_playback.set_checked(state.follow_playback);
        h.dark.set_checked(state.dark);

        let recent_changed = force || state.recent != self.last_state.recent || state.modal_open != self.last_state.modal_open;
        if recent_changed {
            self.rebuild_recent(state);
        }
        let outputs_changed = force
            || state.midi_outputs != self.last_state.midi_outputs
            || state.selected_midi_output != self.last_state.selected_midi_output
            || state.soundfont_name != self.last_state.soundfont_name
            || state.synth_selected != self.last_state.synth_selected
            || state.modal_open != self.last_state.modal_open;
        if outputs_changed {
            self.rebuild_outputs(state);
        }
        let inputs_changed = force
            || state.midi_inputs != self.last_state.midi_inputs
            || state.selected_midi_input != self.last_state.selected_midi_input
            || state.modal_open != self.last_state.modal_open;
        if inputs_changed {
            self.rebuild_inputs(state);
        }
        self.last_state = state.clone();
    }

    fn rebuild_recent(&self, state: &MenuState) {
        let menu = &self.handles.recent_menu;
        clear_submenu(menu);
        if state.recent.is_empty() {
            let empty = MenuItem::new("No Recent Files", false, None);
            let _ = menu.append(&empty);
            return;
        }
        for (i, path) in state.recent.iter().enumerate() {
            let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
            let item = MenuItem::with_id(format!("file.recent.{i}"), escape_mnemonic(&name), !state.modal_open, None);
            let _ = menu.append(&item);
        }
    }

    fn rebuild_outputs(&self, state: &MenuState) {
        let menu = &self.handles.output_menu;
        clear_submenu(menu);
        let sf_label = match &state.soundfont_name {
            Some(n) => format!("SoundFont: {n}"),
            None => "SoundFont (None Chosen Yet)".to_string(),
        };
        let synth = CheckMenuItem::with_id(
            "player.out.synth",
            escape_mnemonic(&sf_label),
            !state.modal_open && state.soundfont_name.is_some(),
            state.synth_selected,
            None,
        );
        let _ = menu.append(&synth);
        for (i, port) in state.midi_outputs.iter().enumerate() {
            let sel = state.selected_midi_output.as_deref() == Some(port.as_str());
            let item =
                CheckMenuItem::with_id(format!("player.out.{i}"), escape_mnemonic(&format!("MIDI: {port}")), !state.modal_open, sel, None);
            let _ = menu.append(&item);
        }
    }

    fn rebuild_inputs(&self, state: &MenuState) {
        let menu = &self.handles.input_menu;
        clear_submenu(menu);
        let none = CheckMenuItem::with_id("player.in.none", "No MIDI Input", !state.modal_open, state.selected_midi_input.is_none(), None);
        let _ = menu.append(&none);
        for (i, port) in state.midi_inputs.iter().enumerate() {
            let sel = state.selected_midi_input.as_deref() == Some(port.as_str());
            let item = CheckMenuItem::with_id(format!("player.in.{i}"), escape_mnemonic(port), !state.modal_open, sel, None);
            let _ = menu.append(&item);
        }
    }
}

impl App {
    pub(super) fn poll_and_sync_macos_menu(&mut self, ctx: &egui::Context) {
        let Some(mut mac) = self.mac_menu.take() else { return };
        let events = mac.drain_events();
        let had_events = !events.is_empty();
        for id in events {
            if let Some(cmd) = mac.decode(&id) {
                self.execute_menu_command(ctx, cmd);
            }
        }
        let (outputs, inputs) = mac.ports();
        let state = self.menu_state(outputs, inputs);
        mac.sync(&state, had_events);
        self.mac_menu = Some(mac);
    }
}
