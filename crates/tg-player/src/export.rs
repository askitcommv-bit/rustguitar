//! Audio export: stems (one file per track), the full mix and a click
//! track, as WAV or FLAC.
//!
//! Two passes over the same deterministic render: the first only measures
//! peaks, the second writes. Every file gets the same gain, so the stems
//! still sum exactly to the mix in a DAW, and that gain keeps the loudest of
//! them below clipping (or brings it to -1 dBFS when normalising). Nothing
//! is held in memory beyond one block per stem.

use crate::offline::{OfflineRenderer, StemSource, load_soundfont};
use std::path::PathBuf;
use std::sync::Arc;
use tg_audio::{AudioWriter, Container, SampleFormat};
use tg_midi::Sequence;

/// Loudest sample after normalising: -1 dBFS leaves room for converters.
const TARGET_PEAK: f32 = 0.891;
/// Never boost more than this (a nearly silent stem stays nearly silent).
const MAX_GAIN: f32 = 16.0;
const BLOCK: usize = 4096;

/// What to render and where.
pub struct ExportSpec {
    pub seq: Arc<Sequence>,
    pub soundfont: PathBuf,
    pub sample_rate: u32,
    /// The song's track count (for the track masks).
    pub track_count: usize,
    /// Seconds of `seq` to render.
    pub range: (f64, f64),
    pub speed: f64,
    /// Tracks in the export, each with its stem file (`None` = only in the mix).
    pub tracks: Vec<(usize, Option<PathBuf>)>,
    /// Optional per-track guitar/bass amp settings (indexed by song track index).
    pub track_amps: Vec<(tg_amp::AmpSettings, Option<Arc<[f32]>>)>,
    pub click: Option<PathBuf>,
    /// Audio tracks in the export, each with its stem file (`None` = only in
    /// the mix), and the song time where `seq` starts.
    pub audio: Vec<(crate::AudioClip, Option<PathBuf>)>,
    pub audio_origin: f64,
    pub mix: Option<PathBuf>,
    pub container: Container,
    pub format: SampleFormat,
    /// Bring the loudest file to -1 dBFS (else only prevent clipping).
    pub normalize: bool,
}

/// What came out.
#[derive(Clone, Debug)]
pub struct ExportReport {
    pub files: Vec<PathBuf>,
    pub seconds: f64,
    /// Gain applied to every file, in dB.
    pub gain_db: f32,
    /// Loudest sample written, in dBFS.
    pub peak_db: f32,
}

fn db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}

/// Run an export. `progress(fraction)` is called after every block; return
/// `false` from it to cancel (written files are then removed).
pub fn export_audio(spec: &ExportSpec, mut progress: impl FnMut(f32) -> bool) -> Result<ExportReport, String> {
    let soundfont = load_soundfont(&spec.soundfont)?;
    // order: instrument tracks, audio tracks (both in the mix), then the click
    let mut sources: Vec<StemSource> = spec.tracks.iter().map(|(t, _)| StemSource::Track(*t)).collect();
    sources.extend((0..spec.audio.len()).map(StemSource::Audio));
    if spec.click.is_some() {
        sources.push(StemSource::Click);
    }
    let clips: Vec<crate::AudioClip> = spec.audio.iter().map(|a| at_rate(&a.0, spec.sample_rate)).collect();
    let files: Vec<Option<&PathBuf>> = spec.tracks.iter().map(|t| t.1.as_ref()).chain(spec.audio.iter().map(|a| a.1.as_ref())).collect();
    if sources.is_empty() {
        return Err("Nothing to export: choose at least one track or the click.".into());
    }
    // stems that go into the mix: instrument and audio tracks
    let n_tracks = spec.tracks.len() + spec.audio.len();
    let new_renderer = || {
        OfflineRenderer::with_amps(
            spec.seq.clone(),
            &soundfont,
            spec.sample_rate,
            &sources,
            spec.track_count,
            spec.range,
            spec.speed,
            &clips,
            spec.audio_origin,
            &spec.track_amps,
        )
    };
    let mut bufs: Vec<Vec<f32>> = vec![Vec::with_capacity(BLOCK * 2); sources.len()];
    let mut mix = Vec::with_capacity(BLOCK * 2);

    // pass 1: peaks of what will be written
    let mut r = new_renderer()?;
    let mut peak = 0.0f32;
    let mut frames_total = 0usize;
    loop {
        let n = r.render(BLOCK, &mut bufs);
        if n == 0 {
            break;
        }
        frames_total += n;
        for (i, b) in bufs.iter().enumerate() {
            let written = if i < n_tracks { files[i].is_some() } else { true };
            if written {
                peak = b.iter().fold(peak, |p, s| p.max(s.abs()));
            }
        }
        if spec.mix.is_some() {
            sum_tracks(&bufs[..n_tracks], &mut mix);
            peak = mix.iter().fold(peak, |p, s| p.max(s.abs()));
        }
        if !progress(r.progress() * 0.5) {
            return Err("Cancelled".into());
        }
    }
    let gain = if peak <= 0.0 {
        1.0
    } else if spec.normalize {
        (TARGET_PEAK / peak).min(MAX_GAIN)
    } else {
        (0.999 / peak).min(1.0)
    };

    // pass 2: the same render, written with one gain for all
    let mut writers: Vec<Option<Box<dyn AudioWriter>>> = Vec::with_capacity(sources.len());
    let mut written: Vec<PathBuf> = Vec::new();
    let open = |path: &PathBuf, files: &mut Vec<PathBuf>| -> Result<Box<dyn AudioWriter>, String> {
        let f = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        files.push(path.clone());
        tg_audio::create(f, spec.container, spec.format, spec.sample_rate, 2).map_err(|e| format!("{}: {e}", path.display()))
    };
    let result = (|| -> Result<(), String> {
        for path in spec.tracks.iter().map(|t| &t.1).chain(spec.audio.iter().map(|a| &a.1)) {
            writers.push(match path {
                Some(p) => Some(open(p, &mut written)?),
                None => None,
            });
        }
        if let Some(p) = &spec.click {
            writers.push(Some(open(p, &mut written)?));
        }
        let mut mix_writer = match &spec.mix {
            Some(p) => Some(open(p, &mut written)?),
            None => None,
        };
        let mut r = new_renderer()?;
        loop {
            let n = r.render(BLOCK, &mut bufs);
            if n == 0 {
                break;
            }
            if let Some(w) = &mut mix_writer {
                sum_tracks(&bufs[..n_tracks], &mut mix);
                mix.iter_mut().for_each(|s| *s *= gain);
                w.write(&mix).map_err(|e| e.to_string())?;
            }
            for (b, w) in bufs.iter_mut().zip(writers.iter_mut()) {
                if let Some(w) = w {
                    b.iter_mut().for_each(|s| *s *= gain);
                    w.write(b).map_err(|e| e.to_string())?;
                }
            }
            if !progress(0.5 + r.progress() * 0.5) {
                return Err("Cancelled".into());
            }
        }
        for w in writers.drain(..).flatten() {
            w.finish().map_err(|e| e.to_string())?;
        }
        if let Some(w) = mix_writer {
            w.finish().map_err(|e| e.to_string())?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        drop(writers);
        for f in &written {
            let _ = std::fs::remove_file(f);
        }
        return Err(e);
    }
    Ok(ExportReport { files: written, seconds: frames_total as f64 / spec.sample_rate as f64, gain_db: db(gain), peak_db: db(peak * gain) })
}

/// An audio track at the export's sample rate (they are decoded at the
/// output's rate; another rate would change their pitch).
fn at_rate(clip: &crate::AudioClip, rate: u32) -> crate::AudioClip {
    if clip.sample_rate == rate {
        return clip.clone();
    }
    let f: Vec<f32> = clip.source.samples().iter().map(|&s| s as f32 / 32768.0).collect();
    let resampled = tg_audio::read::resample(&f, clip.sample_rate, rate);
    let s16: Vec<i16> = resampled.iter().map(|&v| (v * 32767.0).round().clamp(-32768.0, 32767.0) as i16).collect();
    crate::AudioClip { source: Arc::new(tg_stretch::Source::new(s16, rate)), sample_rate: rate, ..clip.clone() }
}

/// The mix of the track stems (the click stays out of it).
fn sum_tracks(stems: &[Vec<f32>], mix: &mut Vec<f32>) {
    mix.clear();
    let Some(first) = stems.first() else { return };
    mix.extend_from_slice(first);
    for s in &stems[1..] {
        for (m, v) in mix.iter_mut().zip(s) {
            *m += v;
        }
    }
}
