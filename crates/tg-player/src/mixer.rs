//! Audio tracks mixed into the synth's output, in the audio callback, in
//! step with the engine: the score position is the clock, and each track
//! reads the audio that belongs to it through a pitch-preserving
//! time-stretcher (`tg_stretch`), so practising at 70% keeps the backing
//! track in tune. Seeks, loop jumps and speed changes crossfade inside the
//! stretcher; stopping fades out.
//!
//! Nothing here allocates: each track's stretcher is built on the UI thread
//! and handed over with the tracks; retired ones go back to be freed there.

use std::sync::Arc;
use tg_stretch::{Cue, Source, Stretcher};

/// One audio track as the player sees it.
#[derive(Clone)]
pub struct AudioClip {
    /// The decoded audio (stereo, at the output's sample rate) and its onsets.
    pub source: Arc<Source>,
    pub sample_rate: u32,
    /// Song time (seconds) where the file starts.
    pub offset: f64,
    pub gain: f32,
}

impl std::fmt::Debug for AudioClip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioClip").field("frames", &self.source.frames()).field("offset", &self.offset).field("gain", &self.gain).finish()
    }
}

/// What the UI hands to the audio thread: the tracks and one stretcher per
/// track (fresh ones; the mixer keeps its running ones for tracks it knows).
pub struct AudioSet {
    pub clips: Arc<[AudioClip]>,
    pub stretchers: Vec<Box<Stretcher>>,
}

impl AudioSet {
    /// Tracks with a new stretcher each (allocates: call on the UI thread).
    pub fn new(clips: Vec<AudioClip>) -> AudioSet {
        let stretchers = clips.iter().map(|c| Box::new(Stretcher::new(c.sample_rate))).collect();
        AudioSet { clips: clips.into(), stretchers }
    }
}

const BLOCK: usize = 1024;

/// The audio tracks the callback plays.
pub(crate) struct Mixer {
    set: AudioSet,
    pub origin: f64,
    scratch_l: Vec<f32>,
    scratch_r: Vec<f32>,
}

impl Mixer {
    pub fn new() -> Self {
        Mixer {
            set: AudioSet { clips: Arc::from(Vec::new()), stretchers: Vec::new() },
            origin: 0.0,
            scratch_l: vec![0.0; BLOCK],
            scratch_r: vec![0.0; BLOCK],
        }
    }

    pub fn is_empty(&self) -> bool {
        self.set.clips.is_empty()
    }

    /// Install new tracks. A track that was already playing keeps its
    /// running stretcher (no restart, no click when only its volume
    /// changed); the old set, holding the unused stretchers, is returned to
    /// be freed off the audio thread.
    pub fn set(&mut self, mut new: AudioSet, origin: f64) -> AudioSet {
        self.origin = origin;
        for (i, clip) in new.clips.iter().enumerate() {
            if let Some(j) = self.set.clips.iter().position(|old| Arc::ptr_eq(&old.source, &clip.source))
                && j < self.set.stretchers.len()
                && i < new.stretchers.len()
            {
                std::mem::swap(&mut new.stretchers[i], &mut self.set.stretchers[j]);
            }
        }
        std::mem::replace(&mut self.set, new)
    }

    /// Add the tracks for `left.len()` frames starting at engine position
    /// `pos` (seconds of the current sequence) at `speed`. `playing` false
    /// (stopped, paused, counting in) lets the stretchers fade out.
    pub fn mix(&mut self, left: &mut [f32], right: &mut [f32], sr: f64, pos: f64, speed: f64, playing: bool) {
        let frames = left.len().min(right.len());
        let set = &mut self.set;
        for (clip, st) in set.clips.iter().zip(set.stretchers.iter_mut()) {
            if !playing && st.is_idle() {
                continue;
            }
            // decoded for another output rate: it would play off-pitch (the app re-decodes)
            if (clip.sample_rate as f64 - sr).abs() > 0.5 {
                continue;
            }
            let rate = clip.sample_rate as f64;
            let mut done = 0;
            while done < frames {
                let n = (frames - done).min(BLOCK);
                // the source position for this chunk, from the score clock
                let at = pos + (done as f64 / rate) * speed;
                let cue = playing.then_some(Cue { position: (at + self.origin - clip.offset) * rate, speed });
                let (l, r) = (&mut self.scratch_l[..n], &mut self.scratch_r[..n]);
                st.process(&clip.source, cue, l, r);
                for k in 0..n {
                    left[done + k] += l[k] * clip.gain;
                    right[done + k] += r[k] * clip.gain;
                }
                done += n;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(frames: usize, offset: f64) -> AudioClip {
        // a ramp: sample value = frame index (mod 30000), both channels
        let samples: Vec<i16> = (0..frames).flat_map(|i| [(i % 30_000) as i16; 2]).collect();
        AudioClip { source: Arc::new(Source::with_onsets(samples, Vec::new())), sample_rate: 48_000, offset, gain: 1.0 }
    }

    #[test]
    fn plays_the_audio_at_the_score_position() {
        let mut m = Mixer::new();
        m.set(AudioSet::new(vec![clip(96_000, 0.5)]), 0.0);
        let (mut l, mut r) = (vec![0.0f32; 256], vec![0.0f32; 256]);
        // score at 1.0 s, file starts at 0.5 s: frame 24000 of the file
        m.mix(&mut l, &mut r, 48_000.0, 1.0, 1.0, true);
        // speed 1 is a bit-exact copy (after the start fade)
        let want = 24_000.0 + 200.0;
        assert!((l[200] * 32768.0 - want).abs() < 1.0, "{}", l[200] * 32768.0);
        // before the file starts: silence
        let mut m = Mixer::new();
        m.set(AudioSet::new(vec![clip(96_000, 5.0)]), 0.0);
        let (mut l, mut r) = (vec![0.0f32; 256], vec![0.0f32; 256]);
        m.mix(&mut l, &mut r, 48_000.0, 1.0, 1.0, true);
        assert!(l.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn a_running_track_keeps_its_stretcher() {
        let mut m = Mixer::new();
        let c = clip(48_000, 0.0);
        m.set(AudioSet::new(vec![c.clone()]), 0.0);
        let before: *const Stretcher = &*m.set.stretchers[0];
        let old = m.set(AudioSet::new(vec![AudioClip { gain: 0.5, ..c }]), 0.0);
        assert!(std::ptr::eq(before, &*m.set.stretchers[0]), "same stretcher after a volume change");
        assert_eq!(old.stretchers.len(), 1, "the spare one goes back to be freed");
    }
}
