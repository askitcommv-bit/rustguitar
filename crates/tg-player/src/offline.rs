//! Offline rendering: the same engine and SoundFont synth as playback, run
//! as fast as the CPU allows instead of in the audio callback. Each stem
//! is its own engine + synthesizer hearing one track (or only the click),
//! so a stem sounds exactly like that track soloed, and the stems of one
//! render sum to the full mix (the synth, its reverb and chorus included,
//! is linear).
//!
//! Stems render side by side, one thread each per block, and stay in step:
//! they stop on the same frame and their tails ring out together.

use crate::command::Command;
use crate::engine::Engine;
use crate::shared::Shared;
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};
use std::sync::Arc;
use tg_midi::{MidiMessage, Sequence};

/// What one stem hears.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StemSource {
    /// One track of the song (index into the song's tracks).
    Track(usize),
    /// The metronome click alone.
    Click,
    /// An audio track (index into the clips given to [`OfflineRenderer::new`]),
    /// time-stretched like in playback.
    Audio(usize),
}

/// After the music stops, render until every stem is this quiet (-80 dBFS)
/// for [`QUIET_SECONDS`], or for at most [`MAX_TAIL_SECONDS`].
const QUIET: f32 = 1e-4;
const QUIET_SECONDS: f64 = 0.4;
const MAX_TAIL_SECONDS: f64 = 6.0;

struct Voice {
    engine: Engine,
    /// The synth (instrument and click stems).
    synth: Option<Box<Synthesizer>>,
    /// Optional per-track guitar/bass amp processor.
    amp: Option<Box<tg_amp::AmpProcessor>>,
    /// An audio track and its stretcher (audio stems), with the song time
    /// where the sequence starts.
    audio: Option<(crate::AudioClip, Box<tg_stretch::Stretcher>, f64)>,
    left: Vec<f32>,
    right: Vec<f32>,
    pending: Vec<(usize, MidiMessage)>,
}

impl Voice {
    /// Render `frames` into `out` (interleaved stereo). With `stop_at`, the
    /// music stops at that frame (notes released) and the rest is tail.
    /// Returns the block's peak.
    fn block(&mut self, frames: usize, stop_at: Option<usize>, sr: f64, out: &mut Vec<f32>) -> f32 {
        if self.audio.is_some() {
            return self.audio_block(frames, stop_at, sr, out);
        }
        let Some(synth) = self.synth.as_mut() else { return 0.0 };
        let pending = &mut self.pending;
        pending.clear();
        let play = stop_at.unwrap_or(frames);
        let mut push = |off: f64, m: MidiMessage| pending.push((((off * sr).round() as usize).min(frames.saturating_sub(1)), m));
        if play > 0 {
            self.engine.advance(play as f64 / sr, &mut push);
        }
        if let Some(at) = stop_at {
            let at = at.min(frames.saturating_sub(1));
            self.engine.apply(Command::Stop, &mut |_, m| pending.push((at, m)));
        }
        pending.sort_by_key(|p| p.0);
        if self.left.len() < frames {
            self.left.resize(frames, 0.0);
            self.right.resize(frames, 0.0);
        }
        let mut cursor = 0;
        for (frame, m) in pending.iter() {
            if *frame > cursor {
                synth.render(&mut self.left[cursor..*frame], &mut self.right[cursor..*frame]);
                cursor = *frame;
            }
            let (b, _) = m.to_bytes();
            synth.process_midi_message((b[0] & 0x0F) as i32, (b[0] & 0xF0) as i32, b[1] as i32, b[2] as i32);
        }
        if cursor < frames {
            synth.render(&mut self.left[cursor..frames], &mut self.right[cursor..frames]);
        }
        if let Some(amp) = self.amp.as_mut() {
            amp.process_stereo(&mut self.left[..frames], &mut self.right[..frames]);
        }
        self.interleave(frames, out)
    }

    /// An audio stem: the stretcher follows the engine's position, exactly
    /// as the live mixer does, and fades out where the music stops.
    fn audio_block(&mut self, frames: usize, stop_at: Option<usize>, sr: f64, out: &mut Vec<f32>) -> f32 {
        let pos = self.engine.position();
        let speed = self.engine.speed();
        let play = stop_at.unwrap_or(frames).min(frames);
        if play > 0 {
            self.engine.advance(play as f64 / sr, &mut |_, _| {});
        }
        if stop_at.is_some() {
            self.engine.apply(Command::Stop, &mut |_, _| {});
        }
        if self.left.len() < frames {
            self.left.resize(frames, 0.0);
            self.right.resize(frames, 0.0);
        }
        let Some((clip, st, origin)) = self.audio.as_mut() else { return 0.0 };
        let rate = clip.sample_rate as f64;
        let playing = self.engine.is_playing() || stop_at.is_some();
        if play > 0 && playing {
            let cue = tg_stretch::Cue { position: (pos + *origin - clip.offset) * rate, speed };
            st.process(&clip.source, Some(cue), &mut self.left[..play], &mut self.right[..play]);
        }
        if play < frames || !playing {
            let from = if playing { play } else { 0 };
            st.process(&clip.source, None, &mut self.left[from..frames], &mut self.right[from..frames]);
        }
        let g = clip.gain;
        for v in self.left[..frames].iter_mut().chain(self.right[..frames].iter_mut()) {
            *v *= g;
        }
        self.interleave(frames, out)
    }

    fn interleave(&self, frames: usize, out: &mut Vec<f32>) -> f32 {
        out.clear();
        let mut peak = 0.0f32;
        for f in 0..frames {
            let (l, r) = (self.left[f], self.right[f]);
            peak = peak.max(l.abs()).max(r.abs());
            out.push(l);
            out.push(r);
        }
        peak
    }
}

/// A render in progress.
pub struct OfflineRenderer {
    voices: Vec<Voice>,
    sr: f64,
    speed: f64,
    start: f64,
    end: f64,
    stopped: bool,
    tail_frames: usize,
    quiet_frames: usize,
    finished: bool,
}

/// Load a SoundFont for offline rendering (shared by every stem).
pub fn load_soundfont(path: &std::path::Path) -> Result<Arc<SoundFont>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut reader = std::io::BufReader::with_capacity(1 << 20, file);
    SoundFont::new(&mut reader).map(Arc::new).map_err(|e| format!("{}: {e:?}", path.display()))
}

impl OfflineRenderer {
    /// Render `seq` from `start` to `end` (seconds of the sequence) at
    /// `speed`, one stem per source. `track_count` is the song's track count;
    /// `audio` are the audio tracks `StemSource::Audio` refers to, and
    /// `audio_origin` the song time where `seq` starts.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        seq: Arc<Sequence>,
        soundfont: &Arc<SoundFont>,
        sample_rate: u32,
        sources: &[StemSource],
        track_count: usize,
        (start, end): (f64, f64),
        speed: f64,
        audio: &[crate::AudioClip],
        audio_origin: f64,
    ) -> Result<Self, String> {
        Self::with_amps(seq, soundfont, sample_rate, sources, track_count, (start, end), speed, audio, audio_origin, &[])
    }

    /// Same as [`OfflineRenderer::new`], with optional per-track amp processors
    /// (`track_amps[t]` applies to `StemSource::Track(t)`).
    #[allow(clippy::too_many_arguments)]
    pub fn with_amps(
        seq: Arc<Sequence>,
        soundfont: &Arc<SoundFont>,
        sample_rate: u32,
        sources: &[StemSource],
        track_count: usize,
        (start, end): (f64, f64),
        speed: f64,
        audio: &[crate::AudioClip],
        audio_origin: f64,
        track_amps: &[(tg_amp::AmpSettings, Option<Arc<[f32]>>)],
    ) -> Result<Self, String> {
        let speed = speed.clamp(0.1, 4.0);
        let mut settings = SynthesizerSettings::new(sample_rate as i32);
        settings.maximum_polyphony = 128;
        let mut voices = Vec::with_capacity(sources.len());
        for &source in sources {
            let amp = match source {
                StemSource::Track(t) => track_amps
                    .get(t)
                    .filter(|(s, _)| s.is_active())
                    .map(|(s, ir)| Box::new(tg_amp::AmpProcessor::new(s.clone(), sample_rate, ir.clone()))),
                _ => None,
            };
            let (synth, audio) = match source {
                StemSource::Audio(i) => {
                    let clip = audio.get(i).ok_or("unknown audio track")?.clone();
                    let st = Box::new(tg_stretch::Stretcher::new(clip.sample_rate));
                    (None, Some((clip, st, audio_origin)))
                }
                _ => {
                    settings.enable_reverb_and_chorus = amp.is_none();
                    let mut synth = Box::new(Synthesizer::new(soundfont, &settings).map_err(|e| format!("{e:?}"))?);
                    synth.set_master_volume(0.5);
                    (Some(synth), None)
                }
            };
            let mut engine = Engine::new(Arc::new(Shared::new()));
            let mut drop_all = |_: f64, _: MidiMessage| {};
            engine.apply(Command::SetSequence { seq: seq.clone(), position: Some(start) }, &mut drop_all);
            let mask: Vec<bool> = (0..track_count).map(|t| source == StemSource::Track(t)).collect();
            engine.apply(Command::SetTracks(mask.into()), &mut drop_all);
            engine.apply(Command::SetMetronome(source == StemSource::Click), &mut drop_all);
            engine.apply(Command::SetSpeed(speed), &mut drop_all);
            voices.push(Voice { engine, synth, amp, audio, left: Vec::new(), right: Vec::new(), pending: Vec::new() });
        }
        let mut r = OfflineRenderer {
            voices,
            sr: sample_rate as f64,
            speed,
            start,
            end: end.max(start),
            stopped: false,
            tail_frames: 0,
            quiet_frames: 0,
            finished: sources.is_empty(),
        };
        // Play: program changes and controllers are chased to `start`; the
        // synth hears them at frame 0 of the first block.
        for v in &mut r.voices {
            let mut first = Vec::new();
            v.engine.apply(Command::Play { from: Some(start), count_in: None }, &mut |_, m| first.push((0usize, m)));
            let Some(synth) = v.synth.as_mut() else { continue };
            for (_, m) in first {
                let (b, _) = m.to_bytes();
                synth.process_midi_message((b[0] & 0x0F) as i32, (b[0] & 0xF0) as i32, b[1] as i32, b[2] as i32);
            }
        }
        Ok(r)
    }

    /// Frames the music lasts at this speed (the tail comes on top).
    pub fn music_frames(&self) -> usize {
        ((self.end - self.start) / self.speed * self.sr).ceil() as usize
    }

    /// 0..1 through the music.
    pub fn progress(&self) -> f32 {
        if self.stopped {
            return 1.0;
        }
        let pos = self.voices.first().map_or(self.end, |v| v.engine.position());
        (((pos - self.start) / (self.end - self.start).max(1e-9)) as f32).clamp(0.0, 1.0)
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Render the next block of up to `frames` into `out[stem]` (interleaved
    /// stereo). Returns the frames rendered; 0 once the tails have died away.
    pub fn render(&mut self, frames: usize, out: &mut [Vec<f32>]) -> usize {
        if self.finished || frames == 0 {
            return 0;
        }
        // where the music ends inside this block (all stems are in step)
        let stop_at = if self.stopped {
            None
        } else {
            let pos = self.voices[0].engine.position();
            let left = ((self.end - pos) / self.speed * self.sr).round().max(0.0) as usize;
            (left < frames).then_some(left)
        };
        let sr = self.sr;
        let peaks: Vec<f32> = std::thread::scope(|s| {
            let handles: Vec<_> =
                self.voices.iter_mut().zip(out.iter_mut()).map(|(v, o)| s.spawn(move || v.block(frames, stop_at, sr, o))).collect();
            handles.into_iter().map(|h| h.join().unwrap_or(0.0)).collect()
        });
        if stop_at.is_some() {
            self.stopped = true;
        }
        if self.stopped {
            self.tail_frames += frames;
            let quiet = peaks.iter().all(|&p| p < QUIET);
            self.quiet_frames = if quiet { self.quiet_frames + frames } else { 0 };
            if self.quiet_frames as f64 >= QUIET_SECONDS * sr || self.tail_frames as f64 >= MAX_TAIL_SECONDS * sr {
                self.finished = true;
            }
        }
        frames
    }
}
