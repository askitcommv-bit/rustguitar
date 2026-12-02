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
use tg_model::{Song, Tick};
use tg_player::{CountIn, Output, Player, Status};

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
    pub count_in: bool,
    pub loop_range: Option<(usize, usize)>,
    pub transpose: i8,
    pub last_build_ms: f64,
    last_request: Instant,
    preview: Option<(Instant, u8, u8)>,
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
            count_in: false,
            loop_range: None,
            transpose: 0,
            last_build_ms: 0.0,
            last_request: Instant::now(),
            preview: None,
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
    }

    pub fn status(&self) -> &Status {
        self.player.status()
    }

    /// Ask for a rebuild if the song or options changed.
    pub fn sync(&mut self, song: &Arc<Song>, revision: u64) {
        let key = (revision, self.loop_range, self.transpose);
        if self.requested == Some(key) {
            return;
        }
        // Debounce bursts of edits while playing; rebuild at once otherwise.
        if self.player.is_playing() && self.last_request.elapsed() < Duration::from_millis(120) && self.requested.is_some() {
            return;
        }
        self.requested = Some(key);
        self.last_request = Instant::now();
        let opts = BuildOptions { transpose: self.transpose, range: self.loop_range };
        let _ = self.tx.send(BuildRequest { song: song.clone(), opts, revision });
    }

    /// Per-frame housekeeping. Returns true if playback just ended.
    pub fn poll(&mut self, song: &Song) -> bool {
        while let Ok(r) = self.rx.try_recv() {
            if r.opts_range != self.loop_range {
                continue; // stale (loop toggled meanwhile)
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
            self.player.set_sequence(r.seq, if fresh { Some(0.0) } else { pos });
            self.apply_loop();
            if let Some(Pending::Play { measure, tick }) = self.pending.take() {
                self.start_at(song, measure, tick);
            }
        }
        self.player.poll()
    }

    fn apply_loop(&mut self) {
        let len = self.player.sequence().length_seconds;
        self.player.set_loop(self.loop_range.map(|_| (0.0, len)));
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
        let measure = match self.loop_range {
            Some((a, b)) if measure < a || measure > b => a,
            _ => measure,
        };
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

    pub fn pause(&mut self) {
        self.pending = None;
        self.player.pause();
    }

    pub fn stop(&mut self) {
        self.pending = None;
        self.player.stop();
    }

    pub fn set_metronome(&mut self, on: bool) {
        self.metronome = on;
        self.player.set_metronome(on);
    }

    /// Mute/solo resolution, applied live.
    pub fn update_tracks(&mut self, song: &Song) {
        let any_solo = song.tracks.iter().any(|t| t.solo);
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
        if self.player.is_playing() {
            return;
        }
        let Some(t) = song.tracks.get(track) else { return };
        let seq = self.player.sequence().clone();
        let route = seq.router.route(t.channel_id);
        let percussion = song.track_is_percussion(track);
        let key = if percussion { fret as i32 } else { t.string_value(string).unwrap_or(0) as i32 + fret as i32 + t.offset as i32 };
        if !(0..=127).contains(&key) {
            return;
        }
        let key = key as u8;
        let channel = if percussion { 9 } else { route.main };
        self.player.send_now(MidiMessage::NoteOff { channel, key });
        self.player.send_now(MidiMessage::NoteOn { channel, key, velocity: 100 });
        self.preview = Some((Instant::now(), channel, key));
    }

    /// Release the preview note after a short time.
    pub fn tick_preview(&mut self) {
        if let Some((t, channel, key)) = self.preview
            && t.elapsed() > Duration::from_millis(700)
        {
            self.player.send_now(MidiMessage::NoteOff { channel, key });
            self.preview = None;
        }
    }
}
