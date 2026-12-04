//! Glue between the document and the real-time player.
//!
//! Sequences are rebuilt on a worker thread whenever the song changes, and
//! hot-swapped into the player at the equivalent position. The UI thread
//! never blocks on a rebuild (TuxGuitar re-parsed the whole song on the UI
//! thread every time play was pressed).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};
use tg_midi::{BuildOptions, MidiMessage, Sequence, build};
use tg_model::{MeasureHeader, Song, Tick};
use tg_player::{CountIn, Output, Player, SpeedRamp, Status, Trainer};

/// What the transport loops: whole measures, or an exact span of score
/// ticks inside them (a beat selection).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoopRegion {
    pub first: usize,
    pub last: usize,
    /// Absolute score ticks `[start, end)`; `None` = the whole measures.
    pub span: Option<(Tick, Tick)>,
}

impl LoopRegion {
    pub fn measures(first: usize, last: usize) -> Self {
        LoopRegion { first: first.min(last), last: first.max(last), span: None }
    }

    /// Loop exactly `[start, end)` (score ticks).
    pub fn ticks(song: &Song, start: Tick, end: Tick) -> Option<Self> {
        if end <= start {
            return None;
        }
        let first = song.header_index_at(start)?;
        let last = song.header_index_at(end - 1)?;
        Some(LoopRegion { first, last, span: Some((start, end)) })
    }

    fn measure_range(&self) -> (usize, usize) {
        (self.first, self.last)
    }

    /// Where playback starts inside the loop.
    fn start(&self, song: &Song) -> (usize, Tick) {
        match self.span {
            Some((a, _)) => (self.first, a),
            None => (self.first, song.headers.get(self.first).map(|h| h.start).unwrap_or(0)),
        }
    }

    fn contains(&self, measure: usize, tick: Tick) -> bool {
        match self.span {
            Some((a, b)) => (a..b).contains(&tick),
            None => (self.first..=self.last).contains(&measure),
        }
    }
}

/// Loop points in seconds of `seq`, a sequence built for exactly the loop's
/// measures (`BuildOptions::range`): all of it for whole measures, or the
/// first occurrence of the tick span.
/// (beat index, fraction through the beat) for an offset into a measure.
pub fn beat_phase(beat_len: Tick, offset: Tick) -> (u32, f32) {
    let beat_len = beat_len.max(1);
    let offset = offset.max(0);
    ((offset / beat_len) as u32, (offset % beat_len) as f32 / beat_len as f32)
}

fn loop_seconds(seq: &Sequence, headers: &[MeasureHeader], region: &LoopRegion) -> Option<(f64, f64)> {
    let len = seq.length_seconds;
    let Some((a, b)) = region.span else { return Some((0.0, len)) };
    let start = seq.expanded_tick(headers, region.first, a, 0)?;
    // the end is exclusive: locate its last tick, then step past it
    let end = seq.expanded_tick(headers, region.last, b - 1, start)? + 1;
    let (s, e) = (seq.tempo_map.seconds_at(start), seq.tempo_map.seconds_at(end).min(len));
    (e > s).then_some((s, e))
}

struct BuildRequest {
    song: Arc<Song>,
    opts: BuildOptions,
    revision: u64,
}

struct BuildResult {
    seq: Arc<Sequence>,
    revision: u64,
    opts_range: Option<(usize, usize)>,
    took: Duration,
}

/// (song revision, loop range, transpose) of the last requested build.
type BuildKey = (u64, Option<(usize, usize)>, i8);

/// What to do once the next sequence arrives.
#[derive(Clone, Copy, Debug)]
enum Pending {
    Play { measure: usize, tick: Tick },
}

pub struct Playback {
    pub player: Player,
    tx: Sender<BuildRequest>,
    rx: Receiver<BuildResult>,
    built_revision: u64,
    requested: Option<BuildKey>,
    pending: Option<Pending>,
    pub metronome: bool,
    pub metronome_volume: f32,
    pub count_in: bool,
    pub loop_region: Option<LoopRegion>,
    /// Loop the engine is currently set to (applied once its sequence is in).
    applied_loop: Option<LoopRegion>,
    /// Measure range of the sequence in the player.
    built_range: Option<(usize, usize)>,
    /// Speed ramp to run while a loop plays (`None` = trainer off).
    ramp: Option<SpeedRamp>,
    trainer: Option<Trainer>,
    /// Speed chosen by the user, restored when the trainer stops.
    manual_speed: f64,
    pub transpose: i8,
    pub last_build_ms: f64,
    last_request: Instant,
    /// Notes sounding for a preview: when they started, how long they
    /// last, and their (channel, key).
    preview: Option<PreviewNotes>,
    /// Audio tracks (as the player plays them), whether one is soloed, and
    /// the song time where the current sequence starts (a loop's own
    /// sequence starts at the loop).
    audio_clips: Vec<tg_player::AudioClip>,
    audio_solo: bool,
    audio_origin: f64,
}

impl Playback {
    pub fn new() -> Self {
        let (tx, worker_rx) = mpsc::channel::<BuildRequest>();
        let (worker_tx, rx) = mpsc::channel::<BuildResult>();
        std::thread::Builder::new()
            .name("sequence-builder".into())
            .spawn(move || {
                while let Ok(mut req) = worker_rx.recv() {
                    // Only the newest request matters.
                    while let Ok(newer) = worker_rx.try_recv() {
                        req = newer;
                    }
                    let t = Instant::now();
                    let seq = Arc::new(build(&req.song, &req.opts));
                    let _ = worker_tx.send(BuildResult { seq, revision: req.revision, opts_range: req.opts.range, took: t.elapsed() });
                }
            })
            .expect("spawn builder");
        Playback {
            player: Player::new(),
            tx,
            rx,
            built_revision: 0,
            requested: None,
            pending: None,
            metronome: false,
            metronome_volume: 1.0,
            count_in: false,
            loop_region: None,
            applied_loop: None,
            built_range: None,
            ramp: None,
            trainer: None,
            manual_speed: 1.0,
            transpose: 0,
            last_build_ms: 0.0,
            last_request: Instant::now(),
            preview: None,
            audio_clips: Vec::new(),
            audio_solo: false,
            audio_origin: 0.0,
        }
    }

    pub fn open_output(&mut self, soundfont: Option<PathBuf>, midi_port: Option<String>) {
        let out = match (soundfont, midi_port) {
            (_, Some(port)) => Output::MidiPort(Some(port)),
            (Some(sf), None) => Output::Synth { soundfont: sf },
            (None, None) => Output::MidiPort(None),
        };
        self.player.open(&out);
        self.player.set_metronome(self.metronome);
        self.player.set_metronome_volume(self.metronome_volume);
    }

    pub fn status(&self) -> &Status {
        self.player.status()
    }

    /// Ask for a rebuild if the song or options changed.
    pub fn sync(&mut self, song: &Arc<Song>, revision: u64) {
        let range = self.loop_region.map(|l| l.measure_range());
        let key = (revision, range, self.transpose);
        if self.requested == Some(key) {
            return;
        }
        // Debounce bursts of edits while playing; rebuild at once otherwise.
        if self.player.is_playing() && self.last_request.elapsed() < Duration::from_millis(120) && self.requested.is_some() {
            return;
        }
        self.requested = Some(key);
        self.last_request = Instant::now();
        let opts = BuildOptions { transpose: self.transpose, range };
        let _ = self.tx.send(BuildRequest { song: song.clone(), opts, revision });
    }

    /// Per-frame housekeeping. Returns true if playback just ended.
    pub fn poll(&mut self, song: &Song) -> bool {
        while let Ok(r) = self.rx.try_recv() {
            if r.opts_range != self.loop_region.map(|l| l.measure_range()) {
                continue; // stale (loop changed meanwhile)
            }
            self.last_build_ms = r.took.as_secs_f64() * 1000.0;
            // Continue at the same musical position in the new sequence.
            let pos = self.score_position(song).and_then(|(m, t)| {
                let old = self.player.sequence().clone();
                let near = old.tempo_map.tick_at(self.player.position());
                r.seq.expanded_tick(&song.headers, m, t, near).map(|tick| r.seq.tempo_map.seconds_at(tick))
            });
            let fresh = self.built_revision == 0;
            self.built_revision = r.revision;
            self.built_range = r.opts_range;
            let pos = if fresh { Some(0.0) } else { pos };
            self.player.set_sequence(r.seq, pos);
            if !self.audio_clips.is_empty() {
                self.audio_origin = self.origin_for(song, r.opts_range);
                self.player.set_audio(self.audio_clips.clone(), self.audio_origin);
            }
            self.apply_loop(song, pos);
            if let Some(Pending::Play { measure, tick }) = self.pending.take() {
                self.start_at(song, measure, tick);
            }
        }
        // A new span inside the same measures needs no rebuild, only new loop points.
        if self.applied_loop != self.loop_region && self.built_range == self.loop_region.map(|l| l.measure_range()) {
            let pos = Some(self.player.position());
            self.apply_loop(song, pos);
        }
        self.run_trainer();
        self.player.poll()
    }

    /// Install the loop points. `pos` is where playback continues in the
    /// current sequence (`None` = unknown). When the loop moved while playing
    /// and that position is outside it, playback jumps to the new loop's start
    /// (otherwise it would play on to the old spot first), and the trainer
    /// starts over for the new passage.
    fn apply_loop(&mut self, song: &Song, pos: Option<f64>) {
        let seconds = self.loop_region.and_then(|l| loop_seconds(self.player.sequence(), &song.headers, &l));
        self.player.set_loop(seconds);
        let moved = self.applied_loop.is_some() && self.applied_loop != self.loop_region;
        self.applied_loop = self.loop_region;
        if self.loop_region.is_none() {
            self.stop_trainer();
            return;
        }
        if moved && self.player.is_playing() {
            if let Some((a, b)) = seconds
                && pos.is_none_or(|p| p < a || p >= b)
            {
                self.player.seek(a);
            }
            self.restart_trainer(song);
        }
    }

    // ---------------------------------------------------------------- trainer

    /// Turn the speed trainer on (with this ramp) or off. It runs while a
    /// loop plays, starting from the ramp's first speed at each Play.
    pub fn set_trainer(&mut self, ramp: Option<SpeedRamp>) {
        if self.ramp == ramp {
            return;
        }
        self.ramp = ramp;
        self.stop_trainer();
    }

    /// The running trainer (loop count, current speed), if any.
    pub fn trainer(&self) -> Option<&Trainer> {
        self.trainer.as_ref()
    }

    /// Set the playback speed by hand (the trainer stops steering it).
    pub fn set_manual_speed(&mut self, speed: f64) {
        self.trainer = None;
        self.manual_speed = speed;
        self.player.set_speed(speed);
    }

    fn start_trainer(&mut self, song: &Song) {
        let (Some(ramp), Some(region)) = (self.ramp, self.loop_region) else { return };
        let base_bpm = song.headers.get(region.first).map(|h| h.tempo.quarter_bpm()).unwrap_or(120.0);
        let mut t = Trainer::new(ramp, base_bpm);
        t.observe(self.player.loop_passes()); // baseline
        self.player.set_speed(t.speed());
        self.trainer = Some(t);
    }

    fn stop_trainer(&mut self) {
        if self.trainer.take().is_some() {
            self.player.set_speed(self.manual_speed);
        }
    }

    fn run_trainer(&mut self) {
        let raw = self.player.loop_passes();
        if let Some(t) = &mut self.trainer
            && let Some(speed) = t.observe(raw)
        {
            self.player.set_speed(speed);
        }
    }

    pub fn is_playing(&self) -> bool {
        self.player.is_playing()
    }

    pub fn is_stale(&self, revision: u64) -> bool {
        self.built_revision != revision
    }

    /// Start playing at a score position (measure + tick inside it).
    pub fn play_from(&mut self, song: &Song, revision: u64, measure: usize, tick: Tick) {
        if self.is_stale(revision) {
            self.pending = Some(Pending::Play { measure, tick });
            return;
        }
        self.start_at(song, measure, tick);
    }

    fn start_at(&mut self, song: &Song, measure: usize, tick: Tick) {
        let seq = self.player.sequence().clone();
        // Outside the loop, start at its beginning; with the trainer, always,
        // so the first pass is a whole one.
        let (measure, tick) = match self.loop_region {
            Some(l) if self.ramp.is_some() || !l.contains(measure, tick) => l.start(song),
            _ => (measure, tick),
        };
        self.start_trainer(song);
        let tick = if Some(measure) != song.header_index_at(tick) { song.headers.get(measure).map(|h| h.start).unwrap_or(0) } else { tick };
        let exp = seq.expanded_tick(&song.headers, measure, tick, 0).unwrap_or(0);
        let from = seq.tempo_map.seconds_at(exp);
        let count_in = self.count_in.then(|| {
            let h = &song.headers[measure.min(song.headers.len().saturating_sub(1))];
            let beat = h.time_signature.beat_length();
            CountIn { beats: h.time_signature.numerator.max(1), beat_seconds: h.tempo.seconds_per_tick() * beat as f64 }
        });
        self.player.play(Some(from), count_in);
    }

    /// While playing: continue from a score position right away (no count-in,
    /// trainer keeps its progress). Inside a loop only positions in the loop
    /// are reachable; elsewhere playback goes to the loop's start.
    pub fn jump_to(&mut self, song: &Song, measure: usize, tick: Tick) {
        let seq = self.player.sequence().clone();
        let (measure, tick) = match self.loop_region {
            Some(l) if !l.contains(measure, tick) => l.start(song),
            _ => (measure, tick),
        };
        if let Some(exp) = seq.expanded_tick(&song.headers, measure, tick, seq.tempo_map.tick_at(self.player.position())) {
            self.player.seek(seq.tempo_map.seconds_at(exp));
        }
    }

    pub fn pause(&mut self) {
        self.pending = None;
        self.player.pause();
    }

    /// Stop (pause keeps the trainer's progress; stop ends it).
    pub fn stop(&mut self) {
        self.pending = None;
        self.player.stop();
        self.stop_trainer();
    }

    /// Start the trainer over now if a loop is playing (after its settings
    /// changed), otherwise at the next Play.
    pub fn restart_trainer(&mut self, song: &Song) {
        self.stop_trainer();
        if self.player.is_playing() && self.loop_region.is_some() {
            self.start_trainer(song);
        }
    }

    pub fn set_metronome(&mut self, on: bool) {
        self.metronome = on;
        self.player.set_metronome(on);
    }

    pub fn set_metronome_volume(&mut self, gain: f32) {
        self.metronome_volume = gain.clamp(0.0, 1.5);
        self.player.set_metronome_volume(self.metronome_volume);
    }

    /// Where the beat is, for visuals: (beat index in the measure, fraction
    /// 0..1 through that beat). `None` while stopped.
    pub fn beat_phase(&self, song: &Song) -> Option<(u32, f32)> {
        // during the count-in the position is held at the start
        if !self.player.is_playing() || self.player.is_counting_in() {
            return None;
        }
        let (m, tick) = self.score_position(song)?;
        let h = song.headers.get(m)?;
        Some(beat_phase(h.time_signature.beat_length(), tick - h.start))
    }

    /// The performance to export: the whole song, or just the loop
    /// (`loop_only`, when a loop is set), with playback's transposition.
    /// Returns the sequence and the seconds of it to render.
    pub fn export_sequence(&self, song: &Song, loop_only: bool) -> Option<(Sequence, (f64, f64))> {
        match (loop_only, self.loop_region) {
            (true, Some(region)) => {
                let seq = build(song, &BuildOptions { transpose: self.transpose, range: Some(region.measure_range()) });
                let range = loop_seconds(&seq, &song.headers, &region)?;
                Some((seq, range))
            }
            _ => {
                let seq = build(song, &BuildOptions { transpose: self.transpose, range: None });
                let len = seq.length_seconds;
                Some((seq, (0.0, len)))
            }
        }
    }

    /// The audio tracks to play with the song. `audio_solo`: an audio track
    /// is soloed, which silences every unsoloed instrument track too.
    pub fn set_audio(&mut self, clips: Vec<tg_player::AudioClip>, audio_solo: bool) {
        self.audio_solo = audio_solo;
        self.audio_clips = clips;
        self.player.set_audio(self.audio_clips.clone(), self.audio_origin);
    }

    /// Song time where an export's sequence starts (the loop's first measure
    /// for a loop export).
    pub fn export_origin(&self, song: &Song, loop_only: bool) -> f64 {
        match (loop_only, self.loop_region) {
            (true, Some(region)) => self.origin_for(song, Some(region.measure_range())),
            _ => 0.0,
        }
    }

    /// Song time (seconds) where the current sequence starts.
    pub fn audio_origin(&self) -> f64 {
        self.audio_origin
    }

    /// The output's sample rate (audio tracks are decoded at it).
    pub fn output_sample_rate(&self) -> u32 {
        self.player.sample_rate().unwrap_or(48_000)
    }

    /// Start and end (seconds, first time through, at full speed) of every
    /// measure, to lay audio waveforms under the measure grid.
    pub fn measure_times(&self, song: &Song) -> Vec<(f64, f64)> {
        let full = build(song, &BuildOptions { transpose: self.transpose, range: None });
        song.headers
            .iter()
            .enumerate()
            .map(|(m, h)| {
                let start = full.expanded_tick(&song.headers, m, h.start, 0);
                let end = start.map(|s| s + h.length());
                match (start, end) {
                    (Some(s), Some(e)) => (full.tempo_map.seconds_at(s), full.tempo_map.seconds_at(e)),
                    _ => (0.0, 0.0),
                }
            })
            .collect()
    }

    /// Song time of the first measure of `range` (0 for the whole song).
    fn origin_for(&self, song: &Song, range: Option<(usize, usize)>) -> f64 {
        let Some((first, _)) = range else { return 0.0 };
        let Some(h) = song.headers.get(first) else { return 0.0 };
        let full = build(song, &BuildOptions { transpose: self.transpose, range: None });
        full.expanded_tick(&song.headers, first, h.start, 0).map_or(0.0, |t| full.tempo_map.seconds_at(t))
    }

    /// Mute/solo resolution, applied live.
    pub fn update_tracks(&mut self, song: &Song) {
        let any_solo = song.tracks.iter().any(|t| t.solo) || self.audio_solo;
        let enabled = song.tracks.iter().map(|t| !t.mute && (!any_solo || t.solo)).collect();
        self.player.set_tracks(enabled);
    }

    /// Current playback position on the score: (measure, tick).
    pub fn score_position(&self, song: &Song) -> Option<(usize, Tick)> {
        let seq = self.player.sequence();
        if seq.order.is_empty() {
            return None;
        }
        let tick = seq.tempo_map.tick_at(self.player.position());
        let (k, t) = seq.locate(&song.headers, tick)?;
        Some((seq.order.get(k)?.index, t))
    }

    pub fn elapsed(&self) -> f64 {
        self.player.position()
    }

    pub fn length(&self) -> f64 {
        self.player.sequence().length_seconds
    }

    /// Play a single note immediately (feedback while entering frets).
    pub fn preview(&mut self, song: &Song, track: usize, string: u8, fret: u8) {
        self.preview_notes(song, track, &[(string, fret)], Duration::from_millis(700));
    }

    /// Sound several (string, fret) notes of a track at once (a chord).
    pub fn preview_notes(&mut self, song: &Song, track: usize, notes: &[(u8, u8)], hold: Duration) {
        let Some(t) = song.tracks.get(track) else { return };
        let percussion = song.track_is_percussion(track);
        let keys: Vec<i32> = notes
            .iter()
            .map(
                |&(string, fret)| {
                    if percussion { fret as i32 } else { t.string_value(string).unwrap_or(0) as i32 + fret as i32 + t.offset as i32 }
                },
            )
            .collect();
        self.preview_keys(song, track, &keys, hold);
    }

    /// Sound MIDI keys on a track's instrument for `hold` (e.g. tuner
    /// reference tones). Nothing sounds while the song plays.
    pub fn preview_keys(&mut self, song: &Song, track: usize, keys: &[i32], hold: Duration) {
        if self.player.is_playing() {
            return;
        }
        let Some(t) = song.tracks.get(track) else { return };
        self.stop_preview();
        let seq = self.player.sequence().clone();
        let route = seq.router.route(t.channel_id);
        let channel = if song.track_is_percussion(track) { 9 } else { route.main };
        let keys: Vec<(u8, u8)> = keys.iter().filter(|k| (0..=127).contains(*k)).map(|&k| (channel, k as u8)).collect();
        for &(channel, key) in &keys {
            self.player.send_now(MidiMessage::NoteOn { channel, key, velocity: 100 });
        }
        if !keys.is_empty() {
            self.preview = Some(PreviewNotes { started: Instant::now(), hold, keys });
        }
    }

    /// Release preview notes now.
    pub fn stop_preview(&mut self) {
        if let Some(p) = self.preview.take() {
            for (channel, key) in p.keys {
                self.player.send_now(MidiMessage::NoteOff { channel, key });
            }
        }
    }

    /// Release the preview notes once their time is up.
    pub fn tick_preview(&mut self) {
        if self.preview.as_ref().is_some_and(|p| p.started.elapsed() > p.hold) {
            self.stop_preview();
        }
    }
}

/// Preview notes sounding now.
struct PreviewNotes {
    started: Instant,
    hold: Duration,
    /// (channel, key)
    keys: Vec<(u8, u8)>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_model::{QUARTER, WHOLE};

    /// Two 4/4 measures at the default tempo (120 BPM: 2 s per measure).
    fn song() -> Song {
        let mut s = Song::new_default();
        s.push_measure();
        s
    }

    #[test]
    fn beat_phase_counts_beats_in_the_measure() {
        assert_eq!(beat_phase(QUARTER, 0), (0, 0.0));
        assert_eq!(beat_phase(QUARTER, QUARTER * 2 + QUARTER / 4), (2, 0.25));
        assert_eq!(beat_phase(0, 5).0, 5, "degenerate beat length doesn't divide by zero");
    }

    fn seq_for(song: &Song, region: &LoopRegion) -> Sequence {
        build(song, &BuildOptions { transpose: 0, range: Some(region.measure_range()) })
    }

    fn approx(a: Option<(f64, f64)>, b: (f64, f64)) {
        let a = a.expect("loop points");
        assert!((a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6, "{a:?} != {b:?}");
    }

    #[test]
    fn whole_measures_loop_the_whole_range_sequence() {
        let s = song();
        let r = LoopRegion::measures(1, 0);
        assert_eq!((r.first, r.last), (0, 1));
        approx(loop_seconds(&seq_for(&s, &r), &s.headers, &r), (0.0, 4.0));
    }

    #[test]
    fn beat_span_loops_between_exact_times() {
        let s = song();
        // from beat 3 of measure 1 to the end of beat 1 of measure 2
        let r = LoopRegion::ticks(&s, 2 * QUARTER, WHOLE + QUARTER).unwrap();
        assert_eq!((r.first, r.last), (0, 1));
        approx(loop_seconds(&seq_for(&s, &r), &s.headers, &r), (1.0, 2.5));
        // a span inside measure 2 only: that sequence starts at measure 2
        let r2 = LoopRegion::ticks(&s, WHOLE + QUARTER, WHOLE + 2 * QUARTER).unwrap();
        assert_eq!((r2.first, r2.last), (1, 1));
        approx(loop_seconds(&seq_for(&s, &r2), &s.headers, &r2), (0.5, 1.0));
        assert!(LoopRegion::ticks(&s, QUARTER, QUARTER).is_none(), "empty span");
    }

    #[test]
    fn playback_starts_inside_the_loop() {
        let s = song();
        let r = LoopRegion::ticks(&s, 2 * QUARTER, WHOLE + QUARTER).unwrap();
        assert!(r.contains(0, 3 * QUARTER));
        assert!(!r.contains(0, QUARTER), "before the span");
        assert!(!r.contains(1, WHOLE + QUARTER), "end is exclusive");
        assert_eq!(r.start(&s), (0, 2 * QUARTER));
        assert_eq!(LoopRegion::measures(1, 1).start(&s), (1, WHOLE));
    }
}
