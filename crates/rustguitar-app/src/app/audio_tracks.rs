//! Audio tracks: a backing track or a recording that plays in sync with
//! the tab, at any practice speed with its pitch kept (`tg_stretch`), in
//! the player next to the synth.
//!
//! * File > Import audio track… (or "+ Audio track" in the track list).
//!   WAV opens directly; other formats need FFmpeg, which the app offers to
//!   download the first time on Windows, or takes from the system elsewhere
//!   (`rg_services::ffmpeg`), so it ships no codecs.
//! * Each track has a volume, mute and solo, and an offset that lines it up
//!   with bar 1 (the track window has nudge buttons and "Bar 1 is here",
//!   pressed while it plays).
//! * The audio tracks of a song are remembered with its file and come back
//!   when it is opened; File > Save project (.rgproj) keeps tab and audio
//!   together to move them to another computer.

use super::App;
use crate::ui_kit::Tokens;
use egui::{Color32, RichText, vec2};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use tg_audio::read::AudioData;

/// What is remembered about an audio track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioTrackRecord {
    pub path: PathBuf,
    /// Song time (seconds) where the file starts: positive = the audio
    /// starts after bar 1, negative = it has an intro before bar 1.
    pub offset: f64,
    pub volume: f32,
    pub mute: bool,
    #[serde(default)]
    pub solo: bool,
}

/// An audio track in the session.
pub(crate) struct AudioTrack {
    pub rec: AudioTrackRecord,
    pub name: String,
    /// Decoded audio (None while loading or after an error).
    pub data: Option<Arc<AudioData>>,
    /// The same audio with its onsets, for the time-stretcher.
    pub source: Option<Arc<tg_stretch::Source>>,
    pub error: Option<String>,
}

/// A decoded file and its stretcher source (onset analysis included),
/// both made on the loader thread.
type Decoded = (AudioData, Arc<tg_stretch::Source>);

/// Something waiting for FFmpeg.
#[derive(Clone, Debug)]
pub(crate) enum NeedsFfmpeg {
    Import(Vec<PathBuf>),
    /// Re-open the audio export (MP3/AAC/OGG/Opus need it).
    Export,
    /// Restore a song's remembered tracks.
    Restore,
}

#[derive(Default)]
pub(crate) struct AudioTracksState {
    pub tracks: Vec<AudioTrack>,
    /// Decodes in flight: (track index by path, result).
    loading: Vec<(PathBuf, mpsc::Receiver<Result<Decoded, String>>)>,
    /// The FFmpeg offer/download window.
    pub ffmpeg_prompt: Option<NeedsFfmpeg>,
    ffmpeg_job: Option<rg_services::ffmpeg::Job>,
    ffmpeg_error: Option<String>,
    /// The track window (index).
    pub editing: Option<usize>,
    /// Changed since the player last heard (rebuild the clips).
    pub dirty: bool,
    /// Where each measure plays (first time through), per song revision.
    measure_times: (u64, Vec<(f64, f64)>),
    /// A track was just imported: scroll the track list to it.
    reveal: bool,
    /// The line-up view's centre (song time) and half width when stopped.
    view: LineupView,
}

pub(crate) struct LineupView {
    pub center: f64,
    /// Seconds shown either side of the centre.
    pub zoom: f64,
}

impl Default for LineupView {
    fn default() -> Self {
        LineupView { center: 0.0, zoom: 1.0 }
    }
}

fn d_rate(t: &AudioTrack) -> f64 {
    t.data.as_ref().map_or(48_000.0, |d| d.sample_rate as f64)
}

/// The recording's waveform around `center` (song time) with the song's
/// beats and bars drawn over it, so a nudge visibly moves the audio
/// against the grid. `grid`: (start, end, beats) of every bar.
#[allow(clippy::too_many_arguments)]
fn lineup_view(
    ui: &mut egui::Ui,
    d: &AudioData,
    offset: f64,
    center: f64,
    half: f64,
    grid: &[(f64, f64, u8)],
    playhead: Option<f64>,
    tk: &Tokens,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(420.0, 120.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, tk.control.gamma_multiply(0.6));
    let (t0, t1) = (center - half, center + half);
    let x_of = |t: f64| rect.min.x + ((t - t0) / (t1 - t0)) as f32 * rect.width();
    let mid = rect.center().y;
    // waveform: the loudest sample per pixel column
    let rate = d.sample_rate as f64;
    let frames = d.frames() as i64;
    let cols = rect.width() as usize;
    for c in 0..cols {
        let ta = t0 + (t1 - t0) * c as f64 / cols as f64 - offset;
        let tb = t0 + (t1 - t0) * (c + 1) as f64 / cols as f64 - offset;
        let (a, b) = (((ta * rate) as i64).clamp(0, frames), ((tb * rate) as i64).clamp(0, frames));
        if b <= a {
            continue;
        }
        let peak = d.samples[a as usize * 2..b as usize * 2].iter().map(|s| s.unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0;
        let h = (peak.sqrt() * (rect.height() * 0.45)).max(0.5);
        let x = rect.min.x + c as f32 + 0.5;
        p.line_segment([egui::pos2(x, mid - h), egui::pos2(x, mid + h)], egui::Stroke::new(1.0, tk.text_muted));
    }
    // beats and bars
    for (m, &(a, b, beats)) in grid.iter().enumerate() {
        if b < t0 || a > t1 {
            continue;
        }
        for k in 0..beats {
            let t = a + (b - a) * k as f64 / beats as f64;
            if t < t0 || t > t1 {
                continue;
            }
            let x = x_of(t);
            let bar = k == 0;
            let color = if bar { tk.accent } else { tk.accent.gamma_multiply(0.45) };
            p.line_segment([egui::pos2(x, rect.min.y), egui::pos2(x, rect.max.y)], egui::Stroke::new(if bar { 1.6 } else { 1.0 }, color));
            if bar {
                p.text(
                    egui::pos2(x + 3.0, rect.min.y + 2.0),
                    egui::Align2::LEFT_TOP,
                    (m + 1).to_string(),
                    egui::FontId::proportional(10.0),
                    tk.accent,
                );
            }
        }
    }
    if let Some(ph) = playhead {
        let x = x_of(ph);
        p.line_segment([egui::pos2(x, rect.min.y), egui::pos2(x, rect.max.y)], egui::Stroke::new(2.0, tk.play));
    }
    if playhead.is_some() {
        ui.ctx().request_repaint();
    }
}

/// The project file format (File > Save project).
#[derive(Serialize, Deserialize)]
struct Project {
    rustguitar_project: u32,
    /// The tab, relative to the project file when possible.
    song: PathBuf,
    audio: Vec<AudioTrackRecord>,
}

pub const PROJECT_EXTENSION: &str = "rgproj";

fn display_name(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Audio".into())
}

/// `path` relative to `base` when it is inside it, else absolute.
fn relative_to(path: &Path, base: &Path) -> PathBuf {
    path.strip_prefix(base).map(Path::to_path_buf).unwrap_or_else(|_| path.to_path_buf())
}

impl App {
    /// The FFmpeg this app may use, if any.
    pub(crate) fn ffmpeg(&self) -> Option<PathBuf> {
        rg_services::ffmpeg::find(&crate::settings::Settings::local_data_dir(), self.settings.ffmpeg_path.as_deref())
    }

    /// File > Import audio track…
    pub(crate) fn import_audio_dialog(&mut self) {
        let dir = self.doc.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf);
        self.files.pick_files(
            crate::file_dialog::Purpose::ImportAudio,
            Some("Import audio track"),
            &[crate::file_dialog::Filter { name: "Audio", extensions: tg_audio::read::IMPORT_EXTENSIONS }],
            dir.as_deref(),
        );
    }

    /// Add audio tracks from files (asks for FFmpeg first when needed).
    pub(crate) fn import_audio(&mut self, files: Vec<PathBuf>) {
        let needs = files.iter().any(|f| !tg_audio::read::is_native(f));
        if needs && self.ffmpeg().is_none() {
            self.audio.ffmpeg_prompt = Some(NeedsFfmpeg::Import(files));
            return;
        }
        for path in files {
            let rec = AudioTrackRecord { path, offset: 0.0, volume: 0.8, mute: false, solo: false };
            self.add_audio_track(rec);
        }
        self.audio.reveal = true;
        self.settings.show_tracks = true;
        self.remember_audio();
    }

    fn add_audio_track(&mut self, rec: AudioTrackRecord) {
        let name = display_name(&rec.path);
        let path = rec.path.clone();
        self.audio.tracks.push(AudioTrack { rec, name, data: None, source: None, error: None });
        self.decode_audio(path);
    }

    /// Decode in the background at the output's sample rate.
    fn decode_audio(&mut self, path: PathBuf) {
        let rate = self.playback.output_sample_rate();
        let ffmpeg = self.ffmpeg();
        let (tx, rx) = mpsc::channel();
        let p = path.clone();
        std::thread::spawn(move || {
            let r = tg_audio::read::read(&p, rate, ffmpeg.as_deref()).map(|d| {
                let source = Arc::new(tg_stretch::Source::new(d.samples.clone(), d.sample_rate));
                (d, source)
            });
            let _ = tx.send(r);
        });
        self.audio.loading.push((path, rx));
    }

    /// Per frame: finished decodes, the FFmpeg download, the player's clips.
    pub(crate) fn audio_tracks_tick(&mut self, ctx: &egui::Context) {
        let mut i = 0;
        while i < self.audio.loading.len() {
            match self.audio.loading[i].1.try_recv() {
                Ok(result) => {
                    let (path, _) = self.audio.loading.remove(i);
                    if let Some(t) = self.audio.tracks.iter_mut().find(|t| t.rec.path == path && t.data.is_none()) {
                        match result {
                            Ok((d, source)) => {
                                t.data = Some(Arc::new(d));
                                t.source = Some(source);
                            }
                            Err(e) => t.error = Some(e),
                        }
                    }
                    self.audio.dirty = true;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    i += 1;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.audio.loading.remove(i);
                }
            }
        }
        if let Some(job) = &self.audio.ffmpeg_job {
            match job.poll() {
                Some(Ok(exe)) => {
                    self.audio.ffmpeg_job = None;
                    self.notify(format!("FFmpeg is ready ({})", exe.display()), false);
                    if let Some(next) = self.audio.ffmpeg_prompt.take() {
                        self.continue_after_ffmpeg(next);
                    }
                }
                Some(Err(e)) => {
                    self.audio.ffmpeg_job = None;
                    self.audio.ffmpeg_error = Some(if e == "Cancelled" { "Download cancelled.".into() } else { e });
                }
                None => ctx.request_repaint_after(std::time::Duration::from_millis(150)),
            }
        }
        if self.audio.dirty {
            self.audio.dirty = false;
            self.send_audio_to_player();
        }
    }

    fn continue_after_ffmpeg(&mut self, next: NeedsFfmpeg) {
        match next {
            NeedsFfmpeg::Import(files) => self.import_audio(files),
            // the export window is still open: Export now works
            NeedsFfmpeg::Export => self.notify("FFmpeg is ready: press Export again", false),
            NeedsFfmpeg::Restore => {
                let paths: Vec<PathBuf> = self.audio.tracks.iter().filter(|t| t.data.is_none()).map(|t| t.rec.path.clone()).collect();
                for t in &mut self.audio.tracks {
                    t.error = None;
                }
                for p in paths {
                    self.decode_audio(p);
                }
            }
        }
    }

    /// Hand the loaded tracks to the player (volume, mute and solo applied).
    pub(crate) fn send_audio_to_player(&mut self) {
        let any_solo = self.audio.tracks.iter().any(|t| t.rec.solo) || self.doc.song.tracks.iter().any(|t| t.solo);
        let clips: Vec<tg_player::AudioClip> = self
            .audio
            .tracks
            .iter()
            .filter(|t| !t.rec.mute && (!any_solo || t.rec.solo))
            .filter_map(|t| {
                let d = t.data.as_ref()?;
                Some(tg_player::AudioClip {
                    source: t.source.clone()?,
                    sample_rate: d.sample_rate,
                    offset: t.rec.offset,
                    gain: t.rec.volume,
                })
            })
            .collect();
        self.playback.set_audio(clips, self.audio.tracks.iter().any(|t| t.rec.solo));
        self.playback.update_tracks(&self.doc.song);
    }

    /// Remember this song's audio tracks (with its file path).
    pub(crate) fn remember_audio(&mut self) {
        self.audio.dirty = true;
        let Some(song) = self.doc.path.as_ref().map(|p| p.to_string_lossy().into_owned()) else { return };
        let recs: Vec<AudioTrackRecord> = self.audio.tracks.iter().map(|t| t.rec.clone()).collect();
        if recs.is_empty() {
            self.settings.song_audio.remove(&song);
        } else {
            self.settings.song_audio.insert(song, recs);
        }
    }

    /// After a song opens: bring back its audio tracks.
    pub(crate) fn restore_audio(&mut self) {
        self.audio.tracks.clear();
        self.audio.loading.clear();
        self.audio.editing = None;
        self.audio.dirty = true;
        let Some(song) = self.doc.path.as_ref().map(|p| p.to_string_lossy().into_owned()) else { return };
        let Some(recs) = self.settings.song_audio.get(&song).cloned() else { return };
        self.load_audio_records(recs);
    }

    fn load_audio_records(&mut self, recs: Vec<AudioTrackRecord>) {
        let needs = recs.iter().any(|r| !tg_audio::read::is_native(&r.path));
        let have = self.ffmpeg().is_some();
        for rec in recs {
            if !rec.path.is_file() {
                let name = display_name(&rec.path);
                self.audio.tracks.push(AudioTrack {
                    error: Some(format!("{} is missing", rec.path.display())),
                    rec,
                    name,
                    data: None,
                    source: None,
                });
                continue;
            }
            if !tg_audio::read::is_native(&rec.path) && !have {
                let name = display_name(&rec.path);
                self.audio.tracks.push(AudioTrack { error: Some("Needs FFmpeg".into()), rec, name, data: None, source: None });
                continue;
            }
            self.add_audio_track(rec);
        }
        if needs && !have {
            self.audio.ffmpeg_prompt = Some(NeedsFfmpeg::Restore);
        }
    }

    /// After the audio output changed: decode again any track made for
    /// another sample rate.
    pub(crate) fn redecode_audio_if_rate_changed(&mut self) {
        let rate = self.playback.output_sample_rate();
        let stale: Vec<PathBuf> = self
            .audio
            .tracks
            .iter()
            .filter(|t| t.data.as_ref().is_some_and(|d| d.sample_rate != rate))
            .map(|t| t.rec.path.clone())
            .collect();
        for t in &mut self.audio.tracks {
            if t.data.as_ref().is_some_and(|d| d.sample_rate != rate) {
                t.data = None;
                t.source = None;
            }
        }
        for p in stale {
            self.decode_audio(p);
        }
        self.audio.dirty = true;
    }

    pub(crate) fn remove_audio_track(&mut self, i: usize) {
        if i < self.audio.tracks.len() {
            self.audio.tracks.remove(i);
            self.audio.editing = None;
            self.remember_audio();
        }
    }

    /// Change one audio track's settings (and remember them).
    pub(crate) fn edit_audio(&mut self, i: usize, f: impl FnOnce(&mut AudioTrackRecord)) {
        if let Some(t) = self.audio.tracks.get_mut(i) {
            f(&mut t.rec);
            self.remember_audio();
        }
    }

    /// The audio rows for the track list (measure times cached per edit).
    pub(crate) fn audio_rows(&mut self, song: &tg_model::Song) -> crate::panels::AudioRows {
        if self.audio.tracks.is_empty() {
            return Default::default();
        }
        if self.audio.measure_times.0 != self.doc.revision || self.audio.measure_times.1.len() != song.headers.len() {
            self.audio.measure_times = (self.doc.revision, self.playback.measure_times(song));
        }
        let tracks = self
            .audio
            .tracks
            .iter()
            .map(|t| crate::panels::AudioRow {
                name: t.name.clone(),
                volume: t.rec.volume,
                mute: t.rec.mute,
                solo: t.rec.solo,
                status: t.error.clone().or_else(|| t.data.is_none().then(|| "Loading…".to_string())),
                peaks: t.data.as_ref().map(|d| (d.peaks.clone(), d.sample_rate)),
                offset: t.rec.offset,
            })
            .collect();
        crate::panels::AudioRows {
            tracks,
            measure_times: self.audio.measure_times.1.clone(),
            reveal_last: std::mem::take(&mut self.audio.reveal),
        }
    }

    // ---------------------------------------------------------------- projects

    /// File > Save project…: the tab plus its audio tracks, in a small
    /// .rgproj file (paths relative to it when they are beside it).
    pub(crate) fn save_project(&mut self) {
        let Some(song) = self.doc.path.clone() else {
            self.notify("Save the song first, then save the project", false);
            return;
        };
        let stem = song.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "project".into());
        let dir = song.parent().map(Path::to_path_buf);
        self.files.save_file(
            crate::file_dialog::Purpose::SaveProject { song_path: song },
            &format!("{stem}.{PROJECT_EXTENSION}"),
            &[crate::file_dialog::Filter { name: "RustGuitar project", extensions: &[PROJECT_EXTENSION] }],
            dir.as_deref(),
        );
    }

    pub(super) fn finish_save_project(&mut self, song: PathBuf, path: PathBuf, target: crate::file_dialog::SaveTarget) {
        let base = path.parent().unwrap_or(Path::new("."));
        let project = Project {
            rustguitar_project: 1,
            song: relative_to(&song, base),
            audio: self.audio.tracks.iter().map(|t| AudioTrackRecord { path: relative_to(&t.rec.path, base), ..t.rec.clone() }).collect(),
        };
        let result = serde_json::to_string_pretty(&project)
            .map_err(|e| e.to_string())
            .and_then(|s| std::fs::write(&path, s).map_err(|e| e.to_string()));
        match result {
            Ok(()) => {
                let msg = format!("Saved project {}", path.display());
                if !self.files.commit_save(&path, target, msg.clone()) {
                    self.notify(msg, false);
                }
            }
            Err(e) => self.fail("Could not save the project", e),
        }
    }

    /// Open a .rgproj: its tab, then its audio tracks.
    pub(crate) fn open_project(&mut self, path: &Path) {
        let base = path.parent().unwrap_or(Path::new("."));
        let project: Project =
            match std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string())) {
                Ok(p) => p,
                Err(e) => {
                    self.fail("Could not open the project", format!("{}\n\n{e}", path.display()));
                    return;
                }
            };
        let resolve = |p: &Path| if p.is_absolute() { p.to_path_buf() } else { base.join(p) };
        let song = resolve(&project.song);
        self.open_path(&song);
        if self.doc.path.as_deref() != Some(song.as_path()) {
            return;
        }
        self.audio.tracks.clear();
        let recs: Vec<AudioTrackRecord> = project.audio.into_iter().map(|r| AudioTrackRecord { path: resolve(&r.path), ..r }).collect();
        self.load_audio_records(recs);
        self.remember_audio();
    }

    // ---------------------------------------------------------------- windows

    /// The FFmpeg offer and download progress. Where FFmpeg isn't downloaded by the app
    /// (Linux and other systems) it shows the system's install command and "Check again".
    pub(crate) fn ffmpeg_window(&mut self, ctx: &egui::Context) {
        use rg_services::ffmpeg::{APPROX_MB, CAN_DOWNLOAD, SOURCE_URL, system_install_command};
        let Some(need) = self.audio.ffmpeg_prompt.clone() else { return };
        let tk = Tokens::for_dark(self.settings.dark);
        let mut open = true;
        let mut download = false;
        let mut browse = false;
        let mut check_again = false;
        let mut cancel = false;
        let progress = self.audio.ffmpeg_job.as_ref().map(|j| j.progress());
        let what = match need {
            NeedsFfmpeg::Import(_) | NeedsFfmpeg::Restore => "This audio format is opened with FFmpeg",
            NeedsFfmpeg::Export => "MP3, AAC, OGG and Opus files are written with FFmpeg",
        };
        let browse_label = if cfg!(windows) { "I have ffmpeg.exe…" } else { "I have FFmpeg elsewhere…" };
        egui::Window::new("FFmpeg")
            .id(egui::Id::unique("ffmpeg_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(400.0);
                ui.label(RichText::new(what).size(15.0).strong());
                ui.add_space(4.0);
                if CAN_DOWNLOAD {
                    ui.label(
                        "RustGuitar keeps its download small and carries no audio codecs. FFmpeg, the free audio and video toolkit, \
                         adds them. It is downloaded once and kept for next time.",
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!(
                            "About {APPROX_MB} MB, the LGPL build from {SOURCE_URL} (the Windows builds ffmpeg.org links to), checked against its published SHA-256."
                        ))
                        .size(11.5)
                        .color(tk.text_muted),
                    );
                } else {
                    ui.label(
                        "RustGuitar carries no audio codecs. It uses FFmpeg, the free audio and video toolkit, from your system.",
                    );
                    ui.add_space(6.0);
                    match system_install_command() {
                        Some(cmd) => {
                            ui.label("Install it with:");
                            ui.horizontal(|ui| {
                                egui::Frame::NONE
                                    .fill(ui.visuals().extreme_bg_color)
                                    .corner_radius(4)
                                    .inner_margin(egui::Margin::symmetric(6, 3))
                                    .show(ui, |ui| ui.add(egui::Label::new(RichText::new(cmd).monospace()).selectable(true)));
                                if ui.small_button("Copy").on_hover_text("Copy the command").clicked() {
                                    ui.ctx().copy_text(cmd.to_string());
                                }
                            });
                        }
                        None => {
                            ui.label("Install the ffmpeg package with your system's package manager.");
                        }
                    }
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Then press Check again. RustGuitar finds the ffmpeg on your PATH; a copy anywhere else works too.")
                            .size(11.5)
                            .color(tk.text_muted),
                    );
                }
                if let Some(e) = &self.audio.ffmpeg_error {
                    ui.add_space(4.0);
                    ui.label(RichText::new(e).color(tk.danger));
                }
                ui.add_space(10.0);
                if let Some(p) = progress {
                    ui.label(p.phase.label());
                    let bar = match p.fraction() {
                        Some(f) => egui::ProgressBar::new(f).show_percentage(),
                        None => egui::ProgressBar::new(0.0).animate(true),
                    };
                    ui.add(bar);
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                } else {
                    egui::Sides::new().show(
                        ui,
                        |ui| {
                            if ui.button(browse_label).clicked() {
                                browse = true;
                            }
                        },
                        |ui| {
                            let (label, width) =
                                if CAN_DOWNLOAD { (format!("Download FFmpeg ({APPROX_MB} MB)"), 180.0) } else { ("Check again".to_string(), 110.0) };
                            let b = egui::Button::new(RichText::new(label).color(Color32::WHITE).strong())
                                .fill(tk.accent)
                                .min_size(vec2(width, 28.0));
                            if ui.add(b).clicked() {
                                if CAN_DOWNLOAD {
                                    download = true;
                                } else {
                                    check_again = true;
                                }
                            }
                            if ui.button("Not now").clicked() {
                                cancel = true;
                            }
                        },
                    );
                }
            });
        if download {
            self.audio.ffmpeg_error = None;
            let ctx2 = ctx.clone();
            let waker: rg_services::Waker = Arc::new(move || ctx2.request_repaint());
            self.audio.ffmpeg_job =
                Some(rg_services::ffmpeg::download(&crate::settings::Settings::local_data_dir(), &crate::product::user_agent(), waker));
        }
        if check_again {
            if self.ffmpeg().is_some() {
                self.audio.ffmpeg_error = None;
                if let Some(next) = self.audio.ffmpeg_prompt.take() {
                    self.continue_after_ffmpeg(next);
                }
            } else {
                self.audio.ffmpeg_error = Some("FFmpeg still isn't there: no ffmpeg program on your PATH.".into());
            }
        }
        if browse {
            if cfg!(windows) {
                self.files.pick_file(
                    crate::file_dialog::Purpose::PickFfmpeg,
                    Some("Where is ffmpeg.exe?"),
                    &[crate::file_dialog::Filter { name: "ffmpeg", extensions: &["exe"] }],
                    None,
                );
            } else {
                self.files.pick_file(crate::file_dialog::Purpose::PickFfmpeg, Some("Where is ffmpeg?"), &[], None);
            }
        }
        if cancel || !open {
            if let Some(j) = self.audio.ffmpeg_job.take() {
                j.cancel();
            } else {
                self.audio.ffmpeg_prompt = None;
                self.audio.ffmpeg_error = None;
            }
        }
    }

    pub(super) fn finish_pick_ffmpeg(&mut self, path: PathBuf) {
        self.settings.ffmpeg_path = Some(path);
        self.audio.ffmpeg_error = None;
        if let Some(next) = self.audio.ffmpeg_prompt.take() {
            self.continue_after_ffmpeg(next);
        }
    }

    /// The audio track window: volume, offset with nudges, "Bar 1 is here".
    pub(crate) fn audio_track_window(&mut self, ctx: &egui::Context) {
        let Some(i) = self.audio.editing.filter(|&i| i < self.audio.tracks.len()) else { return };
        let tk = Tokens::for_dark(self.settings.dark);
        let playing = self.playback.is_playing();
        let song_time = self.playback.player.position() + self.playback.audio_origin();
        // beat grid of the song (first time through each bar)
        let song = self.doc.song.clone();
        if self.audio.measure_times.0 != self.doc.revision || self.audio.measure_times.1.len() != song.headers.len() {
            self.audio.measure_times = (self.doc.revision, self.playback.measure_times(&song));
        }
        let grid: Vec<(f64, f64, u8)> =
            self.audio.measure_times.1.iter().zip(&song.headers).map(|(&(a, b), h)| (a, b, h.time_signature.numerator.max(1))).collect();
        let mut metronome = self.playback.metronome;
        let mut open = true;
        let mut changed = false;
        let mut remove = false;
        let view = &mut self.audio.view;
        let t = &mut self.audio.tracks[i];
        egui::Window::new(format!("Audio track · {}", t.name))
            .id(egui::Id::unique("audio_track_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(RichText::new(t.rec.path.display().to_string()).size(11.0).color(tk.text_muted));
                if let Some(d) = &t.data {
                    ui.label(RichText::new(format!("{:.1} s · {} Hz", d.seconds(), d.sample_rate)).size(11.0).color(tk.text_muted));
                }
                crate::ui_kit::widgets::section(ui, "Volume");
                changed |= ui.add(egui::Slider::new(&mut t.rec.volume, 0.0..=1.5).show_value(false)).changed();

                crate::ui_kit::widgets::section(ui, "Line up with the tab");
                // the waveform against the song's beats: every nudge shows at once
                if let Some(d) = &t.data {
                    let center = if playing { song_time } else { view.center };
                    lineup_view(ui, d, t.rec.offset, center, view.zoom, &grid, playing.then_some(song_time), &tk);
                }
                ui.horizontal(|ui| {
                    ui.label("Starts at");
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut t.rec.offset)
                                .speed(0.002)
                                .range(-600.0..=600.0)
                                .custom_formatter(|v, _| format!("{v:+.3} s")),
                        )
                        .on_hover_text("Song time where the audio file starts: negative skips an intro before bar 1")
                        .changed();
                    ui.add_space(8.0);
                    for (label, d) in [("−100", -0.1), ("−10", -0.01), ("+10", 0.01), ("+100", 0.1)] {
                        if ui.small_button(label).on_hover_text(format!("{label} ms")).clicked() {
                            t.rec.offset += d;
                            changed = true;
                        }
                    }
                    ui.label(RichText::new("ms").size(11.0).color(tk.text_muted));
                });
                ui.horizontal(|ui| {
                    let tap = ui
                        .add_enabled(playing, egui::Button::new("Bar 1 is here"))
                        .on_hover_text("While it plays, press this the moment bar 1 begins in the recording");
                    if tap.clicked() {
                        // the audio heard now becomes bar 1 (song time 0)
                        t.rec.offset -= song_time;
                        changed = true;
                    }
                    // the first clear note (not a faint noise before the music)
                    let first = t.source.as_ref().and_then(|s| {
                        let loudest = s.onsets().iter().map(|o| o.strength).fold(0.0f32, f32::max);
                        s.onsets().iter().find(|o| o.strength >= loudest * 0.25 && loudest > 0.0).map(|o| o.position / d_rate(t))
                    });
                    if ui
                        .add_enabled(first.is_some(), egui::Button::new("First note on bar 1"))
                        .on_hover_text("Line up the recording's first note with the first beat of bar 1")
                        .clicked()
                        && let Some(at) = first
                    {
                        t.rec.offset = -at;
                        view.center = 0.0;
                        changed = true;
                    }
                    ui.toggle_value(&mut metronome, "Click").on_hover_text("Hear the metronome against the recording");
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("View").size(11.0).color(tk.text_muted));
                    if ui.small_button("Bar 1").clicked() {
                        view.center = 0.0;
                    }
                    if ui.small_button("Zoom in").clicked() {
                        view.zoom = (view.zoom * 0.5).max(0.125);
                    }
                    if ui.small_button("Zoom out").clicked() {
                        view.zoom = (view.zoom * 2.0).min(8.0);
                    }
                    ui.label(
                        RichText::new(if playing { "follows the playhead" } else { "beat lines over the audio" })
                            .size(11.0)
                            .color(tk.text_muted),
                    );
                });
                ui.add_space(8.0);
                if ui.button("Remove this audio track").clicked() {
                    remove = true;
                }
            });
        if metronome != self.playback.metronome {
            self.playback.set_metronome(metronome);
        }
        if changed {
            self.remember_audio();
        }
        if remove {
            self.remove_audio_track(i);
        }
        if !open {
            self.audio.editing = None;
        }
    }
}

/// Remembered audio tracks per song file.
pub type SongAudio = HashMap<String, Vec<AudioTrackRecord>>;
