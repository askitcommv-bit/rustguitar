//! Per-track guitar/bass amp, cabinet & reverb tone window (`Track > Amp & tone…`).

use std::path::PathBuf;
use std::sync::Arc;

use egui::{Context, RichText, Slider, Window};
use tg_amp::{AmpPreset, AmpSettings, CabIr};
use tg_player::ChannelAmpSpec;

use super::App;

#[derive(Clone, Default)]
pub(super) struct TrackAmp {
    pub settings: AmpSettings,
    pub cab_ir: Option<CabIr>,
    pub cab_ir_path: Option<PathBuf>,
}

#[derive(Default)]
pub(super) struct AmpState {
    pub open: bool,
    pub tracks: Vec<TrackAmp>,
    last_seq_ptr: usize,
}

impl AmpState {
    pub fn reset(&mut self, track_count: usize) {
        self.tracks = vec![TrackAmp::default(); track_count];
        self.last_seq_ptr = 0;
    }

    pub fn ensure_len(&mut self, track_count: usize) {
        if self.tracks.len() != track_count {
            self.tracks.resize_with(track_count, TrackAmp::default);
        }
    }
}

impl App {
    pub(super) fn open_amp_window(&mut self) {
        self.amp.ensure_len(self.doc.song.tracks.len());
        self.amp.open = true;
    }

    /// Re-sync amp buses to the player whenever a new sequence arrives (routes may
    /// have changed) or when the user edits amp settings.
    pub(super) fn poll_amp_sync(&mut self) {
        self.amp.ensure_len(self.doc.song.tracks.len());
        let ptr = Arc::as_ptr(self.playback.player.sequence()) as usize;
        if ptr != self.amp.last_seq_ptr {
            self.amp.last_seq_ptr = ptr;
            if self.amp.tracks.iter().any(|t| t.settings.is_active()) {
                self.sync_amps();
            }
        }
    }

    pub(super) fn sync_amps(&mut self) {
        self.amp.ensure_len(self.doc.song.tracks.len());
        let seq = self.playback.player.sequence().clone();
        self.amp.last_seq_ptr = Arc::as_ptr(&seq) as usize;
        let mut specs = Vec::new();
        for (ti, track) in self.doc.song.tracks.iter().enumerate() {
            if self.doc.song.track_is_percussion(ti) {
                continue;
            }
            let Some(ta) = self.amp.tracks.get(ti) else { continue };
            if !ta.settings.is_active() {
                continue;
            }
            let route = seq.router.route(track.channel_id);
            let mut channels = vec![route.main];
            if route.effect != route.main {
                channels.push(route.effect);
            }
            specs.push(ChannelAmpSpec { channels, settings: ta.settings.clone(), cab_ir: ta.cab_ir.as_ref().map(|ir| ir.samples.clone()) });
        }
        self.playback.player.set_channel_amps(specs);
    }

    /// Per-track amp specs for offline audio export (`ExportSpec::track_amps`).
    pub(super) fn export_track_amps(&self, export_rate: u32) -> Vec<(AmpSettings, Option<Arc<[f32]>>)> {
        self.doc
            .song
            .tracks
            .iter()
            .enumerate()
            .map(|(ti, _)| {
                if self.doc.song.track_is_percussion(ti) {
                    return (AmpSettings::default(), None);
                }
                let Some(ta) = self.amp.tracks.get(ti) else {
                    return (AmpSettings::default(), None);
                };
                let ir = ta
                    .cab_ir_path
                    .as_ref()
                    .and_then(|p| load_ir_at_rate(p, export_rate).ok().map(|c| c.samples))
                    .or_else(|| ta.cab_ir.as_ref().map(|c| c.samples.clone()));
                (ta.settings.clone(), ir)
            })
            .collect()
    }

    pub(super) fn amp_window(&mut self, ctx: &Context) {
        if !self.amp.open {
            return;
        }
        let song = self.doc.song.clone();
        self.amp.ensure_len(song.tracks.len());
        let ti = self.editor.caret.track.min(song.tracks.len().saturating_sub(1));
        let track_name = song.tracks.get(ti).map(|t| t.name.clone()).unwrap_or_default();
        let is_perc = song.track_is_percussion(ti);
        let synth_active = self.playback.player.plays_audio();

        let mut open = self.amp.open;
        let mut changed = false;
        let mut load_ir = false;
        let mut clear_ir = false;

        Window::new("Amp & tone").open(&mut open).collapsible(false).resizable(false).default_width(360.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.strong(format!("Track {}: {track_name}", ti + 1));
                if !synth_active {
                    ui.weak("(SoundFont synth only)");
                }
            });
            if is_perc {
                ui.add_space(6.0);
                ui.weak("Amp processing is skipped on drum tracks.");
                return;
            }
            ui.separator();

            let ta = &mut self.amp.tracks[ti];
            ui.label("Preset");
            ui.horizontal_wrapped(|ui| {
                for preset in AmpPreset::ALL {
                    let selected = ta.settings.preset == preset;
                    if ui.selectable_label(selected, preset.short_label()).on_hover_text(preset.label()).clicked() && !selected {
                        ta.settings = AmpSettings::from_preset(preset);
                        changed = true;
                    }
                }
            });

            ui.add_space(6.0);
            let active = ta.settings.is_active();
            ui.add_enabled_ui(active, |ui| {
                egui::Grid::new("amp_knobs").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    ui.label("Drive");
                    changed |= ui.add(Slider::new(&mut ta.settings.drive, 0.0..=1.0).fixed_decimals(2)).changed();
                    ui.end_row();

                    ui.label("Bass");
                    changed |= ui.add(Slider::new(&mut ta.settings.bass, -1.0..=1.0).fixed_decimals(2)).changed();
                    ui.end_row();

                    ui.label("Mid");
                    changed |= ui.add(Slider::new(&mut ta.settings.mid, -1.0..=1.0).fixed_decimals(2)).changed();
                    ui.end_row();

                    ui.label("Treble");
                    changed |= ui.add(Slider::new(&mut ta.settings.treble, -1.0..=1.0).fixed_decimals(2)).changed();
                    ui.end_row();

                    ui.label("Presence");
                    changed |= ui.add(Slider::new(&mut ta.settings.presence, -1.0..=1.0).fixed_decimals(2)).changed();
                    ui.end_row();

                    ui.label("Reverb");
                    changed |= ui.add(Slider::new(&mut ta.settings.reverb, 0.0..=1.0).fixed_decimals(2)).changed();
                    ui.end_row();

                    ui.label("Level");
                    changed |= ui.add(Slider::new(&mut ta.settings.level, 0.0..=2.0).fixed_decimals(2)).changed();
                    ui.end_row();
                });

                ui.add_space(6.0);
                ui.separator();
                ui.horizontal(|ui| {
                    changed |= ui.checkbox(&mut ta.settings.cab_enabled, "Speaker cabinet").changed();
                    if ui.button("Load .wav IR…").clicked() {
                        load_ir = true;
                    }
                    if ta.cab_ir.is_some() && ui.button("Built-in cab").clicked() {
                        clear_ir = true;
                    }
                });
                if let Some(ir) = &ta.cab_ir {
                    ui.label(RichText::new(format!("Cabinet IR: {} ({} samples)", ir.name, ir.samples.len())).small().weak());
                } else if ta.settings.cab_enabled {
                    ui.label(RichText::new("Cabinet: built-in speaker voicing").small().weak());
                }
            });
        });

        self.amp.open = open;

        if clear_ir {
            self.amp.tracks[ti].cab_ir = None;
            self.amp.tracks[ti].cab_ir_path = None;
            changed = true;
        }
        if load_ir {
            self.files.pick_file(
                crate::file_dialog::Purpose::LoadCabIr { track: ti },
                Some("Load Cabinet IR"),
                &[crate::file_dialog::Filter { name: "Cabinet IR (WAV)", extensions: &["wav"] }],
                None,
            );
        }
        if changed {
            self.sync_amps();
        }
    }

    pub(super) fn finish_load_cab_ir(&mut self, track: usize, path: std::path::PathBuf) {
        self.amp.ensure_len(self.doc.song.tracks.len());
        let ti = track.min(self.amp.tracks.len().saturating_sub(1));
        let sr = self.playback.player.sample_rate().unwrap_or(48_000);
        match load_ir_at_rate(&path, sr) {
            Ok(ir) => {
                self.notify(format!("Loaded cabinet IR: {}", ir.name), false);
                self.amp.tracks[ti].cab_ir = Some(ir);
                self.amp.tracks[ti].cab_ir_path = Some(path);
                self.amp.tracks[ti].settings.cab_enabled = true;
                self.sync_amps();
            }
            Err(e) => self.fail("Could not load cabinet IR", e),
        }
    }
}

fn load_ir_at_rate(path: &std::path::Path, sample_rate: u32) -> Result<CabIr, String> {
    let data = tg_audio::read::read_wav(path, sample_rate)?;
    // Downmix interleaved stereo i16 to mono f32
    let mono: Vec<f32> = data
        .samples
        .as_chunks::<2>()
        .0
        .iter()
        .take(tg_amp::MAX_IR_SAMPLES)
        .map(|&[l, r]| (f32::from(l) + f32::from(r)) / (2.0 * 32768.0))
        .collect();
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Custom IR".into());
    CabIr::from_mono(name, &mono, data.sample_rate, sample_rate).ok_or_else(|| "WAV file contains no audio samples".into())
}
