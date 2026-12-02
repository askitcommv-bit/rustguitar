//! Persisted preferences.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub soundfont: Option<PathBuf>,
    /// Use a system MIDI port instead of the built-in synth.
    pub midi_port: Option<String>,
    pub zoom: f32,
    pub show_notation: bool,
    pub show_tab: bool,
    pub show_fretboard: bool,
    pub dark: bool,
    pub metronome: bool,
    pub count_in: bool,
    pub follow: bool,
    pub master_volume: f32,
    pub recent: Vec<PathBuf>,
    pub last_dir: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            soundfont: None,
            midi_port: None,
            zoom: 1.0,
            show_notation: true,
            show_tab: true,
            show_fretboard: true,
            dark: false,
            metronome: false,
            count_in: false,
            follow: true,
            master_volume: 0.6,
            recent: Vec::new(),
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

    /// First SoundFont found next to the executable or in the working dir.
    pub fn find_soundfont() -> Option<PathBuf> {
        let mut dirs = vec![PathBuf::from("soundfont")];
        if let Ok(exe) = std::env::current_exe()
            && let Some(d) = exe.parent()
        {
            dirs.push(d.join("soundfont"));
            dirs.push(d.join("../../soundfont"));
        }
        for d in dirs {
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
}
