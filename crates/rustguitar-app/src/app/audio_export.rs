//! File > Export > Audio: stems (one file per track), the full mix and a
//! click track, as WAV or FLAC, rendered offline by the built-in SoundFont
//! synth (`tg_player::export`). The render runs on a background thread
//! with a progress bar and Cancel; the window stays usable meanwhile.

use super::App;
use crate::ui_kit::{Tokens, widgets};
use egui::{Color32, RichText, vec2};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use tg_audio::{Container, SampleFormat};
use tg_player::export::{ExportReport, ExportSpec};

/// Export choices remembered between sessions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioExportPrefs {
    pub flac: bool,
    /// 16, 24 or 32 (float, WAV only).
    pub bits: u32,
    pub sample_rate: u32,
    pub stems: bool,
    pub mix: bool,
    pub click: bool,
    pub normalize: bool,
    pub folder: Option<PathBuf>,
}

impl Default for AudioExportPrefs {
    fn default() -> Self {
        AudioExportPrefs { flac: false, bits: 24, sample_rate: 48_000, stems: true, mix: true, click: false, normalize: true, folder: None }
    }
}

/// A running export.
struct Running {
    progress: Arc<AtomicU32>,
    cancel: Arc<AtomicBool>,
    done: mpsc::Receiver<Result<ExportReport, String>>,
}

#[derive(Default)]
pub(super) struct AudioExportWindow {
    pub open: bool,
    tracks: Vec<bool>,
    loop_only: bool,
    at_speed: bool,
    name: String,
    running: Option<Running>,
}

impl App {
    pub(super) fn open_audio_export(&mut self) {
        let name = self.doc_stem();
        let song = &self.doc.song;
        let any_solo = song.tracks.iter().any(|t| t.solo);
        let w = &mut self.audio_export;
        // start from what is audible now
        w.tracks = song.tracks.iter().map(|t| !t.mute && (!any_solo || t.solo)).collect();
        w.name = name;
        w.loop_only = false;
        w.at_speed = false;
        w.open = true;
        // first time: next to the song
        if self.settings.audio_export.folder.is_none() {
            self.settings.audio_export.folder = self.doc.path.as_ref().and_then(|p| p.parent()).map(|p| p.to_path_buf());
        }
    }

    pub(super) fn audio_export_window(&mut self, ctx: &egui::Context) {
        self.poll_audio_export(ctx);
        if !self.audio_export.open {
            return;
        }
        let tk = Tokens::for_dark(self.settings.dark);
        let song = self.doc.song.clone();
        let speed = self.playback.player.speed();
        let has_loop = self.playback.loop_region.is_some();
        let soundfont = self.settings.soundfont.clone().filter(|p| p.exists());
        let mut prefs = self.settings.audio_export.clone();
        let mut open = true;
        let mut start = false;
        let mut cancel = false;
        let w = &mut self.audio_export;
        if w.tracks.len() != song.tracks.len() {
            w.tracks.resize(song.tracks.len(), true);
        }
        let running = w.running.as_ref().map(|r| f32::from_bits(r.progress.load(Ordering::Relaxed)));
        egui::Window::new("Export audio")
            .id(egui::Id::unique("audio_export"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.add_enabled_ui(running.is_none(), |ui| {
                    widgets::section(ui, "TRACKS");
                    for (t, track) in song.tracks.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(4.0, 14.0), egui::Sense::hover());
                            ui.painter().rect_filled(r, 1.0, Color32::from_rgb(track.color.r, track.color.g, track.color.b));
                            ui.checkbox(&mut w.tracks[t], &track.name);
                        });
                    }

                    widgets::section(ui, "FILES");
                    ui.checkbox(&mut prefs.stems, "One file per track (stems)");
                    ui.checkbox(&mut prefs.mix, "The full mix");
                    ui.checkbox(&mut prefs.click, "A click track (the metronome on its own)");

                    widgets::section(ui, "FORMAT");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut prefs.flac, false, "WAV");
                        ui.selectable_value(&mut prefs.flac, true, "FLAC");
                        ui.add_space(10.0);
                        ui.selectable_value(&mut prefs.bits, 16, "16-bit");
                        ui.selectable_value(&mut prefs.bits, 24, "24-bit");
                        ui.add_enabled_ui(!prefs.flac, |ui| {
                            ui.selectable_value(&mut prefs.bits, 32, "32-bit float");
                        });
                    });
                    if prefs.flac && prefs.bits == 32 {
                        prefs.bits = 24;
                    }
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut prefs.sample_rate, 44_100, "44.1 kHz");
                        ui.selectable_value(&mut prefs.sample_rate, 48_000, "48 kHz");
                    });

                    widgets::section(ui, "WHAT TO PLAY");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut w.loop_only, false, "Whole song");
                        ui.add_enabled_ui(has_loop, |ui| {
                            ui.selectable_value(&mut w.loop_only, true, "The loop").on_disabled_hover_text("Set a loop first (Ctrl+L)");
                        });
                    });
                    if !has_loop {
                        w.loop_only = false;
                    }
                    let speed_label = format!("At the current speed ({:.0}%)", speed * 100.0);
                    ui.add_enabled((speed - 1.0).abs() > 0.005, egui::Checkbox::new(&mut w.at_speed, speed_label));
                    ui.checkbox(&mut prefs.normalize, "Normalise: loudest point at -1 dB (same gain for every file)");

                    widgets::section(ui, "SAVE TO");
                    ui.horizontal(|ui| {
                        let folder = prefs.folder.as_ref().map_or("Choose a folder…".to_string(), |p| p.display().to_string());
                        if ui.button(RichText::new(folder).size(12.0)).clicked()
                            && let Some(p) = rfd::FileDialog::new().set_title("Export audio to").pick_folder()
                        {
                            prefs.folder = Some(p);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Name");
                        ui.add(egui::TextEdit::singleline(&mut w.name).desired_width(200.0));
                    });
                    let ext = if prefs.flac { "flac" } else { "wav" };
                    let example = if prefs.stems {
                        format!("{} - 1 {}.{ext}", w.name.trim(), song.tracks.first().map_or("Track", |t| t.name.as_str()))
                    } else {
                        format!("{} - mix.{ext}", w.name.trim())
                    };
                    ui.label(RichText::new(format!("Files like \"{example}\"")).size(11.0).color(tk.text_muted));
                });

                ui.add_space(8.0);
                if soundfont.is_none() {
                    ui.label(
                        RichText::new("Audio export uses the built-in synth: choose a SoundFont first (Player > Get SoundFonts).")
                            .color(tk.danger),
                    );
                }
                if let Some(p) = running {
                    ui.add(egui::ProgressBar::new(p).show_percentage().animate(true));
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                } else {
                    let ready = soundfont.is_some()
                        && prefs.folder.is_some()
                        && !w.name.trim().is_empty()
                        && w.tracks.iter().any(|t| *t)
                        && (prefs.stems || prefs.mix || prefs.click);
                    let b = egui::Button::new(RichText::new("Export").color(Color32::WHITE).strong())
                        .fill(tk.accent)
                        .min_size(vec2(100.0, 28.0));
                    if ui.add_enabled(ready, b).clicked() {
                        start = true;
                    }
                }
            });

        if cancel && let Some(r) = &self.audio_export.running {
            r.cancel.store(true, Ordering::Relaxed);
        }
        if start && let Some(sf) = soundfont {
            self.start_audio_export(&song, sf, &prefs, speed);
        }
        self.settings.audio_export = prefs;
        if !open {
            if let Some(r) = &self.audio_export.running {
                r.cancel.store(true, Ordering::Relaxed);
            }
            self.audio_export.open = false;
        }
    }

    fn start_audio_export(&mut self, song: &tg_model::Song, soundfont: PathBuf, prefs: &AudioExportPrefs, speed: f64) {
        let w = &self.audio_export;
        let Some((seq, range)) = self.playback.export_sequence(song, w.loop_only) else {
            self.fail("Could not export audio", "The loop could not be located in the song.");
            return;
        };
        let Some(folder) = prefs.folder.clone() else { return };
        let container = if prefs.flac { Container::Flac } else { Container::Wav };
        let ext = container.extension();
        let base = sanitize(w.name.trim());
        let file = |label: &str| folder.join(format!("{base} - {}.{ext}", sanitize(label)));
        let tracks: Vec<(usize, Option<PathBuf>)> = w
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, on)| **on)
            .map(|(t, _)| (t, prefs.stems.then(|| file(&format!("{} {}", t + 1, song.tracks[t].name)))))
            .collect();
        let spec = ExportSpec {
            seq: Arc::new(seq),
            soundfont,
            sample_rate: prefs.sample_rate,
            track_count: song.tracks.len(),
            range,
            speed: if w.at_speed { speed } else { 1.0 },
            tracks,
            click: prefs.click.then(|| file("click")),
            mix: prefs.mix.then(|| file("mix")),
            container,
            format: match prefs.bits {
                16 => SampleFormat::Int16,
                32 => SampleFormat::Float32,
                _ => SampleFormat::Int24,
            },
            normalize: prefs.normalize,
        };
        let progress = Arc::new(AtomicU32::new(0f32.to_bits()));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (p, c) = (progress.clone(), cancel.clone());
        std::thread::spawn(move || {
            let r = tg_player::export::export_audio(&spec, |f| {
                p.store(f.to_bits(), Ordering::Relaxed);
                !c.load(Ordering::Relaxed)
            });
            let _ = tx.send(r);
        });
        self.audio_export.running = Some(Running { progress, cancel, done: rx });
    }

    /// Report a finished export (also when its window was closed).
    fn poll_audio_export(&mut self, ctx: &egui::Context) {
        let Some(r) = &self.audio_export.running else { return };
        match r.done.try_recv() {
            Ok(result) => {
                self.audio_export.running = None;
                match result {
                    Ok(report) => {
                        let n = report.files.len();
                        let folder = report.files.first().and_then(|f| f.parent()).map(|p| p.display().to_string()).unwrap_or_default();
                        self.notify(
                            format!("Exported {n} file{} ({:.0} s) to {folder}", if n == 1 { "" } else { "s" }, report.seconds),
                            false,
                        );
                        self.audio_export.open = false;
                    }
                    Err(e) if e == "Cancelled" => self.notify("Audio export cancelled", false),
                    Err(e) => self.fail("Could not export audio", e),
                }
            }
            Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            Err(mpsc::TryRecvError::Disconnected) => self.audio_export.running = None,
        }
    }
}

/// A file name from a track or song name (no characters Windows refuses).
fn sanitize(s: &str) -> String {
    let t: String = s.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c }).collect();
    let t = t.trim().trim_end_matches('.').to_string();
    if t.is_empty() { "audio".into() } else { t }
}
