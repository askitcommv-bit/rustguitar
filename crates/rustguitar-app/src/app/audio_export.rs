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

/// The kind of file written. WAV and FLAC are built in; the others are
/// encoded by FFmpeg (downloaded on first use).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileType {
    #[default]
    Wav,
    Flac,
    Mp3,
    M4a,
    Ogg,
    Opus,
}

impl FileType {
    const ALL: [FileType; 6] = [FileType::Wav, FileType::Flac, FileType::Mp3, FileType::M4a, FileType::Ogg, FileType::Opus];

    fn label(self) -> &'static str {
        match self {
            FileType::Wav => "WAV",
            FileType::Flac => "FLAC",
            FileType::Mp3 => "MP3",
            FileType::M4a => "AAC",
            FileType::Ogg => "OGG",
            FileType::Opus => "Opus",
        }
    }

    fn extension(self) -> &'static str {
        match self {
            FileType::Wav => "wav",
            FileType::Flac => "flac",
            FileType::Mp3 => "mp3",
            FileType::M4a => "m4a",
            FileType::Ogg => "ogg",
            FileType::Opus => "opus",
        }
    }

    /// FFmpeg codec options (None = written by RustGuitar itself).
    fn ffmpeg_args(self) -> Option<&'static [&'static str]> {
        match self {
            FileType::Wav | FileType::Flac => None,
            FileType::Mp3 => Some(&["-c:a", "libmp3lame", "-b:a", "320k"]),
            FileType::M4a => Some(&["-c:a", "aac", "-b:a", "256k"]),
            FileType::Ogg => Some(&["-c:a", "libvorbis", "-q:a", "6"]),
            FileType::Opus => Some(&["-c:a", "libopus", "-b:a", "160k"]),
        }
    }
}

/// Export choices remembered between sessions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioExportPrefs {
    pub flac: bool,
    pub file_type: FileType,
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
        AudioExportPrefs {
            flac: false,
            file_type: FileType::Wav,
            bits: 24,
            sample_rate: 48_000,
            stems: true,
            mix: true,
            click: false,
            normalize: true,
            folder: None,
        }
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
    /// Audio tracks in the export (by index).
    audio: Vec<bool>,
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
        w.audio = self.audio.tracks.iter().map(|t| !t.rec.mute && t.source.is_some()).collect();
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
        let ffmpeg = self.ffmpeg();
        let has_ffmpeg = ffmpeg.is_some();
        let mut prefs = self.settings.audio_export.clone();
        let mut open = true;
        let mut start = false;
        let mut cancel = false;
        let audio_names: Vec<(String, bool)> = self.audio.tracks.iter().map(|t| (t.name.clone(), t.source.is_some())).collect();
        let w = &mut self.audio_export;
        if w.tracks.len() != song.tracks.len() {
            w.tracks.resize(song.tracks.len(), true);
        }
        if w.audio.len() != audio_names.len() {
            w.audio.resize(audio_names.len(), true);
        }
        let running = w.running.as_ref().map(|r| f32::from_bits(r.progress.load(Ordering::Relaxed)));
        let mut pick_folder = false;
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

                    for (i, (name, ready)) in audio_names.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(4.0, 14.0), egui::Sense::hover());
                            ui.painter().rect_filled(r, 1.0, Color32::from_rgb(0x8A, 0x8F, 0x98));
                            ui.add_enabled(*ready, egui::Checkbox::new(&mut w.audio[i], format!("{name} (audio)")));
                        });
                    }

                    widgets::section(ui, "FILES");
                    ui.checkbox(&mut prefs.stems, "One file per track (stems)");
                    ui.checkbox(&mut prefs.mix, "The full mix");
                    ui.checkbox(&mut prefs.click, "A click track (the metronome on its own)");

                    widgets::section(ui, "FORMAT");
                    // older settings only knew WAV/FLAC
                    if prefs.flac && prefs.file_type == FileType::Wav {
                        prefs.file_type = FileType::Flac;
                        prefs.flac = false;
                    }
                    ui.horizontal(|ui| {
                        for ft in FileType::ALL {
                            let tip = if ft.ffmpeg_args().is_none() {
                                "Built in"
                            } else if rg_services::ffmpeg::CAN_DOWNLOAD {
                                "Written by FFmpeg (downloaded once, when first needed)"
                            } else {
                                "Written by your system's FFmpeg"
                            };
                            ui.selectable_value(&mut prefs.file_type, ft, ft.label()).on_hover_text(tip);
                        }
                    });
                    if prefs.file_type.ffmpeg_args().is_none() {
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut prefs.bits, 16, "16-bit");
                            ui.selectable_value(&mut prefs.bits, 24, "24-bit");
                            ui.add_enabled_ui(prefs.file_type == FileType::Wav, |ui| {
                                ui.selectable_value(&mut prefs.bits, 32, "32-bit float");
                            });
                        });
                        if prefs.file_type == FileType::Flac && prefs.bits == 32 {
                            prefs.bits = 24;
                        }
                    } else if !has_ffmpeg {
                        ui.label(
                            RichText::new(if rg_services::ffmpeg::CAN_DOWNLOAD {
                                "Needs FFmpeg: RustGuitar offers to download it when you export."
                            } else {
                                "Needs FFmpeg (the ffmpeg package): RustGuitar shows how to install it when you export."
                            })
                            .size(11.0)
                            .color(tk.text_muted),
                        );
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
                        if ui.button(RichText::new(folder).size(12.0)).clicked() {
                            pick_folder = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Name");
                        ui.add(egui::TextEdit::singleline(&mut w.name).desired_width(200.0));
                    });
                    let ext = prefs.file_type.extension();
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
                        && (w.tracks.iter().any(|t| *t) || w.audio.iter().any(|a| *a))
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
        if pick_folder {
            self.files.pick_folder(crate::file_dialog::Purpose::PickExportFolder, "Export audio to");
        }
        if start && let Some(sf) = soundfont {
            if prefs.file_type.ffmpeg_args().is_some() && ffmpeg.is_none() {
                self.audio.ffmpeg_prompt = Some(super::audio_tracks::NeedsFfmpeg::Export);
            } else {
                self.start_audio_export(&song, sf, &prefs, speed, ffmpeg);
            }
        }
        self.settings.audio_export = prefs;
        if !open {
            if let Some(r) = &self.audio_export.running {
                r.cancel.store(true, Ordering::Relaxed);
            }
            self.audio_export.open = false;
        }
    }

    /// Developer snapshots: export everything as `ext` into `folder`, the
    /// way the Export button does.
    #[cfg(feature = "snapshot")]
    pub(super) fn snapshot_export(&mut self, ext: &str, folder: PathBuf) {
        self.open_audio_export();
        let mut prefs = self.settings.audio_export.clone();
        prefs.file_type = FileType::ALL.into_iter().find(|f| f.extension() == ext).unwrap_or(FileType::Wav);
        prefs.folder = Some(folder);
        prefs.mix = true;
        prefs.stems = true;
        let song = self.doc.song.clone();
        let Some(sf) = self.settings.soundfont.clone() else { return };
        let speed = self.playback.player.speed();
        let ffmpeg = self.ffmpeg();
        self.start_audio_export(&song, sf, &prefs, speed, ffmpeg);
    }

    fn start_audio_export(
        &mut self,
        song: &tg_model::Song,
        soundfont: PathBuf,
        prefs: &AudioExportPrefs,
        speed: f64,
        ffmpeg: Option<PathBuf>,
    ) {
        let w = &self.audio_export;
        let Some((seq, range)) = self.playback.export_sequence(song, w.loop_only) else {
            self.fail("Could not export audio", "The loop could not be located in the song.");
            return;
        };
        let Some(final_folder) = prefs.folder.clone() else { return };
        let encoded = prefs.file_type.ffmpeg_args();
        // FFmpeg formats: render WAVs into a temporary folder, then encode them
        let folder = if encoded.is_some() {
            std::env::temp_dir().join(format!("rustguitar-export-{}", std::process::id()))
        } else {
            final_folder.clone()
        };
        if encoded.is_some() {
            let _ = std::fs::create_dir_all(&folder);
        }
        let container = if prefs.file_type == FileType::Flac { Container::Flac } else { Container::Wav };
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
        let audio: Vec<(tg_player::AudioClip, Option<PathBuf>)> = self
            .audio
            .tracks
            .iter()
            .zip(&w.audio)
            .filter(|(_, on)| **on)
            .filter_map(|(t, _)| {
                let clip = tg_player::AudioClip {
                    source: t.source.clone()?,
                    sample_rate: t.data.as_ref()?.sample_rate,
                    offset: t.rec.offset,
                    gain: t.rec.volume,
                };
                Some((clip, prefs.stems.then(|| file(&t.name))))
            })
            .collect();
        let audio_origin = self.playback.export_origin(song, w.loop_only);
        let track_amps = self.export_track_amps(prefs.sample_rate);
        let spec = ExportSpec {
            audio,
            audio_origin,
            seq: Arc::new(seq),
            soundfont,
            sample_rate: prefs.sample_rate,
            track_count: song.tracks.len(),
            range,
            speed: if w.at_speed { speed } else { 1.0 },
            tracks,
            track_amps,
            click: prefs.click.then(|| file("click")),
            mix: prefs.mix.then(|| file("mix")),
            container,
            format: match (encoded.is_some(), prefs.bits) {
                // lossy encoders get the full float signal
                (true, _) => SampleFormat::Float32,
                (_, 16) => SampleFormat::Int16,
                (_, 32) => SampleFormat::Float32,
                _ => SampleFormat::Int24,
            },
            normalize: prefs.normalize,
        };
        let progress = Arc::new(AtomicU32::new(0f32.to_bits()));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (p, c) = (progress.clone(), cancel.clone());
        let out_ext = prefs.file_type.extension();
        let temp_folder = encoded.is_some().then(|| folder.clone());
        std::thread::spawn(move || {
            let r = tg_player::export::export_audio(&spec, |f| {
                p.store((f * if encoded.is_some() { 0.8 } else { 1.0 }).to_bits(), Ordering::Relaxed);
                !c.load(Ordering::Relaxed)
            });
            // encode the rendered WAVs with FFmpeg, then remove them
            let r = match (r, encoded, ffmpeg) {
                (Ok(mut report), Some(args), Some(ff)) => {
                    let mut out = Vec::new();
                    let mut failed = None;
                    let n = report.files.len().max(1);
                    for (k, wav) in report.files.iter().enumerate() {
                        let name = wav.with_extension(out_ext).file_name().map(|f| f.to_os_string()).unwrap_or_default();
                        let target = final_folder.join(name);
                        match tg_audio::read::encode_ffmpeg(&ff, wav, &target, args) {
                            Ok(()) => out.push(target),
                            Err(e) => failed = Some(e),
                        }
                        let _ = std::fs::remove_file(wav);
                        p.store((0.8 + 0.2 * (k + 1) as f32 / n as f32).to_bits(), Ordering::Relaxed);
                    }
                    match failed {
                        Some(e) => Err(format!("FFmpeg could not write the files: {e}")),
                        None => {
                            report.files = out;
                            Ok(report)
                        }
                    }
                }
                (r, _, _) => r,
            };
            if let Some(t) = &temp_folder {
                let _ = std::fs::remove_dir_all(t);
            }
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
