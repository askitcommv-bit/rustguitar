//! Persisted preferences.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub soundfont: Option<PathBuf>,
    /// Use a system MIDI port instead of the built-in synth.
    pub midi_port: Option<String>,
    /// MIDI input (a keyboard or a drum kit). `None` listens to nothing.
    pub midi_input: Option<String>,
    /// Old learned drum pads (incoming note, GM key). Folded into
    /// [`Self::layout_maps`] once, then left empty.
    pub drum_map: Vec<(u8, u8)>,
    /// Which picture the controller plays. `None` plays notes as they arrive.
    pub input_layout: Option<crate::midi_map::LayoutKind>,
    /// Keys learned for each layout.
    pub layout_maps: crate::midi_map::LayoutMaps,
    pub zoom: f32,
    pub show_notation: bool,
    pub show_tab: bool,
    pub show_lyrics: bool,
    /// Chord diagrams above the staff (names are always shown).
    pub chord_diagrams: bool,
    /// The score on one line, scrolling sideways.
    pub horizontal: bool,
    /// How the horizontal view follows playback.
    pub horizontal_follow: crate::score_view::HorizontalFollow,
    pub show_fretboard: bool,
    /// The edit panel (durations, effects...) on the left.
    pub show_inspector: bool,
    /// The track list & mixer panel at the bottom.
    pub show_tracks: bool,
    pub trainer: TrainerSettings,
    /// Stack all tracks in the score view instead of showing only the current one.
    pub multi_track: bool,
    pub dark: bool,
    pub metronome: bool,
    /// Click loudness (gain on the click velocities): 0.0 ..= 1.5, 1.0 = default.
    pub metronome_volume: f32,
    pub count_in: bool,
    pub follow: bool,
    pub master_volume: f32,
    pub master_muted: bool,
    pub recent: Vec<PathBuf>,
    pub print: crate::print_window::PrintPrefs,
    pub tuner: crate::app::TunerPrefs,
    pub audio_export: crate::app::AudioExportPrefs,
    /// The user's own tuning presets (Track properties).
    pub tuning_presets: Vec<crate::tunings::CustomTuning>,
    /// An FFmpeg the user pointed to (instead of downloading one, or the one on PATH).
    pub ffmpeg_path: Option<PathBuf>,
    /// The "install a music font" tip (systems without one) was closed: never shown again.
    pub music_font_tip_seen: bool,
    /// The first-launch "download a SoundFont" offer was closed or completed.
    pub sound_offer_seen: bool,
    /// Audio tracks remembered per song file.
    pub song_audio: crate::app::SongAudio,
    pub last_dir: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            soundfont: None,
            midi_port: None,
            midi_input: None,
            drum_map: Vec::new(),
            input_layout: None,
            layout_maps: Default::default(),
            zoom: 1.0,
            show_notation: true,
            show_tab: true,
            show_lyrics: true,
            chord_diagrams: false,
            horizontal: false,
            horizontal_follow: Default::default(),
            show_fretboard: true,
            show_inspector: true,
            show_tracks: true,
            trainer: TrainerSettings::default(),
            multi_track: false,
            dark: false,
            metronome: false,
            metronome_volume: 1.0,
            count_in: false,
            follow: true,
            master_volume: 0.6,
            master_muted: false,
            recent: Vec::new(),
            print: Default::default(),
            tuner: Default::default(),
            audio_export: Default::default(),
            tuning_presets: Vec::new(),
            ffmpeg_path: None,
            music_font_tip_seen: false,
            sound_offer_seen: false,
            song_audio: Default::default(),
            last_dir: None,
        }
    }
}

impl Settings {
    pub fn add_recent(&mut self, p: &Path) {
        self.recent.retain(|r| r != p);
        self.recent.insert(0, p.to_path_buf());
        self.recent.truncate(10);
        self.last_dir = p.parent().map(|d| d.to_path_buf());
    }

    /// Folders searched for SoundFonts, in order: the working dir, next to
    /// the executable, and the ones downloaded with Player → Get SoundFonts.
    pub fn soundfont_dirs() -> Vec<PathBuf> {
        let mut dirs = vec![PathBuf::from("soundfont")];
        if let Ok(exe) = std::env::current_exe()
            && let Some(d) = exe.parent()
        {
            dirs.push(d.join("soundfont"));
            dirs.push(d.join("../../soundfont"));
        }
        dirs.push(Self::user_soundfont_dir());
        // SoundFonts from the system's packages (fluid-soundfont-gm, timgm6mb-soundfont, …):
        // Debian/Ubuntu, then Fedora/Arch/openSUSE
        #[cfg(all(unix, not(target_os = "macos")))]
        dirs.extend(["/usr/share/sounds/sf2", "/usr/share/soundfonts"].map(PathBuf::from));
        #[cfg(target_os = "macos")]
        dirs.extend(["/opt/homebrew/share/soundfonts", "/usr/local/share/soundfonts", "/Library/Audio/Sounds/Banks"].map(PathBuf::from));
        dirs
    }

    /// First SoundFont found in [`Settings::soundfont_dirs`].
    pub fn find_soundfont() -> Option<PathBuf> {
        for d in Self::soundfont_dirs() {
            if let Ok(rd) = std::fs::read_dir(&d) {
                let mut found: Vec<PathBuf> = rd
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sf2")))
                    .collect();
                found.sort();
                if let Some(p) = found.into_iter().next() {
                    return Some(p);
                }
            }
        }
        None
    }

    /// The per-user *local* data folder (`%LOCALAPPDATA%\RustGuitar`):
    /// large downloads (SoundFonts, FFmpeg) that shouldn't roam.
    pub fn local_data_dir() -> PathBuf {
        #[cfg(windows)]
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p| p.is_absolute()) {
            return local.join(crate::build_info::NAME);
        }
        crate::product::data_dir()
    }

    /// Where downloaded SoundFonts go: the per-user *local* data folder
    /// (`%LOCALAPPDATA%\RustGuitar\soundfont`), since they are large and
    /// shouldn't roam with the profile; elsewhere next to the settings.
    pub fn user_soundfont_dir() -> PathBuf {
        #[cfg(windows)]
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p| p.is_absolute()) {
            return local.join(crate::build_info::NAME).join("soundfont");
        }
        crate::product::data_dir().join("soundfont")
    }

    /// The user's Downloads folder, where browser downloads land. On Linux it is the one
    /// `~/.config/user-dirs.dirs` names (its name follows the desktop's language).
    pub fn downloads_dir() -> Option<PathBuf> {
        let home = std::env::home_dir()?;
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or(home.join(".config"));
            if let Some(dir) = std::fs::read_to_string(config.join("user-dirs.dirs")).ok().and_then(|t| xdg_download_dir(&t, &home))
                && dir.is_dir()
            {
                return Some(dir);
            }
        }
        Some(home.join("Downloads")).filter(|d| d.is_dir())
    }
}

/// `XDG_DOWNLOAD_DIR` from a `user-dirs.dirs` file (`XDG_DOWNLOAD_DIR="$HOME/Téléchargements"`).
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
fn xdg_download_dir(user_dirs: &str, home: &Path) -> Option<PathBuf> {
    let value = user_dirs.lines().find_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR="))?.trim().trim_matches('"');
    let dir = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(value),
    };
    (dir.is_absolute() && dir != home).then_some(dir)
}

/// Speed trainer setup, as the user enters it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TrainerSettings {
    pub enabled: bool,
    /// Start, target and step in BPM instead of percent of the written tempo.
    pub bpm: bool,
    pub start: f32,
    pub target: f32,
    pub step: f32,
    /// Loops played at each speed before stepping up.
    pub every: u32,
}

impl Default for TrainerSettings {
    fn default() -> Self {
        TrainerSettings { enabled: false, bpm: false, start: 70.0, target: 100.0, step: 5.0, every: 2 }
    }
}

impl TrainerSettings {
    pub fn ramp(&self) -> tg_player::SpeedRamp {
        let amount = |v: f32| if self.bpm { tg_player::Amount::Bpm(v as f64) } else { tg_player::Amount::Percent(v as f64) };
        tg_player::SpeedRamp { start: amount(self.start), target: amount(self.target), step: amount(self.step), every: self.every.max(1) }
    }

    /// Switch units, converting the values with the written tempo.
    pub fn set_bpm(&mut self, bpm: bool, base_bpm: f32) {
        if bpm == self.bpm || base_bpm <= 0.0 {
            self.bpm = bpm;
            return;
        }
        let k = if bpm { base_bpm / 100.0 } else { 100.0 / base_bpm };
        for v in [&mut self.start, &mut self.target, &mut self.step] {
            *v = (*v * k).round().max(1.0);
        }
        self.bpm = bpm;
    }
}

// user-dirs.dirs exists on Linux (and the paths below are absolute only on Unix)
#[cfg(all(test, unix, not(target_os = "macos")))]
mod tests {
    use super::xdg_download_dir;
    use std::path::{Path, PathBuf};

    #[test]
    fn reads_the_localized_downloads_folder() {
        let home = Path::new("/home/ana");
        let dirs = "# written by xdg-user-dirs-update\nXDG_DESKTOP_DIR=\"$HOME/Bureau\"\nXDG_DOWNLOAD_DIR=\"$HOME/Téléchargements\"\n";
        assert_eq!(xdg_download_dir(dirs, home), Some(PathBuf::from("/home/ana/Téléchargements")));
        assert_eq!(xdg_download_dir("XDG_DOWNLOAD_DIR=\"/data/dl\"\n", home), Some(PathBuf::from("/data/dl")));
        // "$HOME" alone means the folder is turned off
        assert_eq!(xdg_download_dir("XDG_DOWNLOAD_DIR=\"$HOME/\"\n", home), None);
        assert_eq!(xdg_download_dir("XDG_MUSIC_DIR=\"$HOME/Music\"\n", home), None);
    }
}
