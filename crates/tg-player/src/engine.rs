//! The transport: a deterministic, allocation-free event scheduler.
//!
//! The engine owns no thread and no device. A backend calls
//! [`Engine::advance`] with the amount of *real* time that elapsed (an audio
//! block, or the wall-clock delta in the MIDI-port thread) and receives every
//! message due in that window together with its offset inside the window, so
//! the synthesizer backend can apply events sample-accurately.
//!
//! Compared with TuxGuitar's `MidiSequencerImpl` (a 10 ms polling timer that
//! rounded the tick counter on every wake-up):
//! * no drift: positions are absolute times from an exact tempo map;
//! * no ±10 ms jitter: events land on their exact sample;
//! * speed changes, mute/solo, metronome and loop toggles apply instantly
//!   without rebuilding the sequence;
//! * seeking chases controller/program/bend state instead of resetting the
//!   synth, and re-strikes notes that are still sounding at the new position;
//! * stopping releases exactly the notes that are sounding (no stuck notes,
//!   no blanket resets that kill reverb tails of other channels).

use crate::command::{Command, CountIn};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tg_midi::message::{PITCH_BEND_CENTER, cc};
use tg_midi::{METRONOME_TRACK, MidiMessage, Sequence};

use crate::shared::Shared;

const NO_TRACK: u16 = u16::MAX;
/// Notes shorter than this at the start position are not re-struck.
const RESTRIKE_MIN_REMAINING: f64 = 0.08;

pub struct Engine {
    seq: Arc<Sequence>,
    cursor: usize,
    pos: f64,
    playing: bool,
    speed: f64,
    metronome: bool,
    metronome_gain: f32,
    loop_range: Option<(f64, f64)>,
    track_enabled: Arc<[bool]>,
    /// Track owning each sounding (channel, key), `NO_TRACK` when silent.
    active: Box<[u16; 16 * 128]>,
    count_in: Option<CountInState>,
    shared: Arc<Shared>,
    /// Retired allocations handed back to the UI thread for dropping.
    pub(crate) garbage: Vec<Arc<Sequence>>,
}

struct CountInState {
    elapsed: f64,
    next_click: u8,
    beats: u8,
    beat_seconds: f64,
}

impl Engine {
    pub fn new(shared: Arc<Shared>) -> Self {
        Engine {
            seq: Arc::new(Sequence::default()),
            cursor: 0,
            pos: 0.0,
            playing: false,
            speed: 1.0,
            metronome: false,
            metronome_gain: 1.0,
            loop_range: None,
            track_enabled: Arc::from(Vec::new()),
            active: Box::new([NO_TRACK; 16 * 128]),
            count_in: None,
            shared,
            garbage: Vec::with_capacity(8),
        }
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn position(&self) -> f64 {
        self.pos
    }

    pub fn speed(&self) -> f64 {
        self.speed
    }

    fn track_on(&self, track: u16) -> bool {
        if track == METRONOME_TRACK {
            return self.metronome || self.count_in.is_some();
        }
        self.track_enabled.get(track as usize).copied().unwrap_or(true)
    }

    /// Apply one command. Messages that must be sent immediately go to `emit`
    /// with offset 0.
    pub fn apply(&mut self, cmd: Command, emit: &mut impl FnMut(f64, MidiMessage)) {
        match cmd {
            Command::SetSequence { seq, position } => {
                self.release_all(0.0, emit);
                let old = std::mem::replace(&mut self.seq, seq);
                self.garbage.push(old);
                let p = position.unwrap_or(self.pos).clamp(0.0, self.seq.length_seconds);
                self.jump(p, 0.0, emit);
            }
            Command::Play { from, count_in } => {
                self.release_all(0.0, emit);
                let p = from.unwrap_or(self.pos);
                self.playing = true;
                self.count_in = count_in.map(|CountIn { beats, beat_seconds }| CountInState {
                    elapsed: 0.0,
                    next_click: 0,
                    beats,
                    beat_seconds: beat_seconds.max(0.05),
                });
                self.jump(p, 0.0, emit);
                if self.count_in.is_none() {
                    self.restrike(0.0, emit);
                }
            }
            Command::Pause => {
                self.playing = false;
                self.count_in = None;
                self.release_all(0.0, emit);
            }
            Command::Stop => {
                self.playing = false;
                self.count_in = None;
                self.release_all(0.0, emit);
                self.jump(0.0, 0.0, emit);
            }
            Command::Seek(p) => {
                self.release_all(0.0, emit);
                self.jump(p, 0.0, emit);
                if self.playing && self.count_in.is_none() {
                    self.restrike(0.0, emit);
                }
            }
            Command::SetSpeed(s) => self.speed = s.clamp(0.05, 4.0),
            Command::SetMetronome(on) => self.metronome = on,
            Command::SetMetronomeVolume(g) => self.metronome_gain = g.clamp(0.0, 1.5),
            Command::SetLoop(range) => self.loop_range = range,
            Command::SetTracks(enabled) => {
                self.track_enabled = enabled;
                // Silence notes of tracks that just got muted.
                for i in 0..self.active.len() {
                    let t = self.active[i];
                    if t != NO_TRACK && !self.track_on(t) {
                        self.active[i] = NO_TRACK;
                        emit(0.0, MidiMessage::NoteOff { channel: (i / 128) as u8, key: (i % 128) as u8 });
                    }
                }
            }
            Command::Immediate(msg) => emit(0.0, msg),
            // audio tracks are mixed by the synth backend, not the engine
            Command::SetAudio { .. } => {}
            Command::Panic => {
                self.release_all(0.0, emit);
                for ch in 0..16 {
                    emit(0.0, MidiMessage::ControlChange { channel: ch, controller: cc::ALL_SOUND_OFF, value: 0 });
                    emit(0.0, MidiMessage::PitchBend { channel: ch, value: PITCH_BEND_CENTER });
                }
            }
        }
        self.publish();
    }

    /// Move to `p` (song seconds), re-sending controller state.
    fn jump(&mut self, p: f64, at: f64, emit: &mut impl FnMut(f64, MidiMessage)) {
        self.pos = p.max(0.0);
        self.cursor = self.seq.event_index_at(self.pos);
        for m in self.seq.chase_state(self.pos) {
            emit(at, m);
        }
    }

    fn restrike(&mut self, at: f64, emit: &mut impl FnMut(f64, MidiMessage)) {
        let seq = self.seq.clone();
        for n in seq.notes_sounding_at(self.pos) {
            if n.end - self.pos >= RESTRIKE_MIN_REMAINING && self.track_on(n.track) {
                let i = n.channel as usize * 128 + n.key as usize;
                if self.active[i] == NO_TRACK {
                    self.active[i] = n.track;
                    emit(at, MidiMessage::NoteOn { channel: n.channel, key: n.key, velocity: n.velocity });
                }
            }
        }
    }

    fn release_all(&mut self, at: f64, emit: &mut impl FnMut(f64, MidiMessage)) {
        for i in 0..self.active.len() {
            if self.active[i] != NO_TRACK {
                self.active[i] = NO_TRACK;
                emit(at, MidiMessage::NoteOff { channel: (i / 128) as u8, key: (i % 128) as u8 });
            }
        }
    }

    /// Click velocity after the metronome volume (0 = silent click).
    fn click_velocity(&self, base: u8) -> u8 {
        (base as f32 * self.metronome_gain).round().clamp(0.0, 127.0) as u8
    }

    fn dispatch(&mut self, track: u16, msg: MidiMessage, at: f64, emit: &mut impl FnMut(f64, MidiMessage)) {
        match msg {
            MidiMessage::NoteOn { channel, key, velocity } => {
                if !self.track_on(track) {
                    return;
                }
                let msg = if track == METRONOME_TRACK {
                    let velocity = self.click_velocity(velocity);
                    if velocity == 0 {
                        return;
                    }
                    MidiMessage::NoteOn { channel, key, velocity }
                } else {
                    msg
                };
                let i = (channel as usize & 15) * 128 + (key as usize & 127);
                if self.active[i] != NO_TRACK {
                    emit(at, MidiMessage::NoteOff { channel, key });
                }
                self.active[i] = track;
                emit(at, msg);
            }
            MidiMessage::NoteOff { channel, key } => {
                let i = (channel as usize & 15) * 128 + (key as usize & 127);
                if self.active[i] != NO_TRACK {
                    self.active[i] = NO_TRACK;
                    emit(at, msg);
                }
            }
            _ => emit(at, msg),
        }
    }

    /// Real seconds until the next event (for the MIDI-port thread's sleep).
    pub fn time_to_next_event(&self) -> Option<f64> {
        if !self.playing {
            return None;
        }
        if let Some(ci) = &self.count_in {
            let next = (ci.next_click.min(ci.beats) as f64 * ci.beat_seconds).min(ci.beats as f64 * ci.beat_seconds);
            return Some(((next - ci.elapsed) / self.speed).max(0.0));
        }
        let end = self.end_time();
        let t = self.seq.events.get(self.cursor).map(|e| e.time.min(end)).unwrap_or(end);
        Some(((t - self.pos) / self.speed).max(0.0))
    }

    fn end_time(&self) -> f64 {
        match self.loop_range {
            Some((_, b)) => b.min(self.seq.length_seconds),
            None => self.seq.length_seconds,
        }
    }

    /// Advance by `wall` real seconds, emitting messages with their offset
    /// (in real seconds) from the start of this window.
    pub fn advance(&mut self, wall: f64, emit: &mut impl FnMut(f64, MidiMessage)) {
        if !self.playing || wall <= 0.0 {
            return;
        }
        let mut t = 0.0;

        // Count-in clicks before the music starts.
        let accent_click = self.click_velocity(110);
        if let Some(ci) = &mut self.count_in {
            let total = ci.beats as f64 * ci.beat_seconds;
            let from = ci.elapsed;
            let to = (from + wall * self.speed).min(total);
            while ci.next_click < ci.beats && (ci.next_click as f64) * ci.beat_seconds < to {
                let bt = ci.next_click as f64 * ci.beat_seconds;
                let key = if ci.next_click == 0 { 76 } else { 77 };
                let off = ((bt - from) / self.speed).max(0.0);
                emit(off, MidiMessage::NoteOn { channel: 9, key, velocity: accent_click });
                emit(off + ci.beat_seconds / self.speed * 0.5, MidiMessage::NoteOff { channel: 9, key });
                ci.next_click += 1;
            }
            ci.elapsed = to;
            if to < total {
                self.publish();
                return;
            }
            t = (total - from) / self.speed;
            self.count_in = None;
            self.restrike(t, emit);
        }

        let seq = self.seq.clone();
        loop {
            let end = self.end_time();
            let next = seq.events.get(self.cursor);
            match next {
                Some(e) if e.time < end => {
                    let dt = ((e.time - self.pos) / self.speed).max(0.0);
                    if t + dt > wall {
                        self.pos += (wall - t) * self.speed;
                        break;
                    }
                    t += dt;
                    self.pos = self.pos.max(e.time);
                    self.cursor += 1;
                    self.dispatch(e.track, e.msg, t, emit);
                }
                _ => {
                    let dt = ((end - self.pos) / self.speed).max(0.0);
                    if t + dt > wall {
                        self.pos += (wall - t) * self.speed;
                        break;
                    }
                    t += dt;
                    self.release_all(t, emit);
                    match self.loop_range {
                        Some((a, b)) if b - a > 0.05 => {
                            self.jump(a, t, emit);
                            self.shared.loop_passes.fetch_add(1, Ordering::Release);
                        }
                        _ => {
                            self.playing = false;
                            self.pos = end;
                            self.shared.finished.fetch_add(1, Ordering::Release);
                            break;
                        }
                    }
                }
            }
        }
        self.publish();
    }

    fn publish(&self) {
        self.shared.publish(self.pos, self.playing, self.speed, self.count_in.is_some());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_midi::{BuildOptions, build};
    use tg_model::*;

    fn engine_with(song: &Song) -> Engine {
        let mut e = Engine::new(Arc::new(Shared::new()));
        let seq = Arc::new(build(song, &BuildOptions::default()));
        e.apply(Command::SetSequence { seq, position: Some(0.0) }, &mut |_, _| {});
        e
    }

    fn quarter_song() -> Song {
        let mut song = Song::new_default();
        let m = &mut song.tracks[0].measures[0];
        m.beats.clear();
        for i in 0..4 {
            let mut b = Beat::new(i * QUARTER);
            b.voices[0] = Voice {
                duration: Duration::new(NoteValue::Quarter),
                notes: vec![Note::new(1, i as u8)],
                empty: false,
                ..Default::default()
            };
            m.beats.push(b);
        }
        song
    }

    fn collect(e: &mut Engine, block: f64, total: f64) -> Vec<(f64, MidiMessage)> {
        let mut out = Vec::new();
        let mut t = 0.0;
        while t < total {
            let base = t;
            e.advance(block, &mut |off, m| out.push((base + off, m)));
            t += block;
        }
        out
    }

    #[test]
    fn events_are_sample_exact_regardless_of_block_size() {
        for block in [0.001, 0.0107, 0.023, 0.1] {
            let mut e = engine_with(&quarter_song());
            e.apply(Command::Play { from: Some(0.0), count_in: None }, &mut |_, _| {});
            let ons: Vec<f64> = collect(&mut e, block, 2.5)
                .into_iter()
                .filter(|(_, m)| matches!(m, MidiMessage::NoteOn { channel: 0, .. }))
                .map(|(t, _)| t)
                .collect();
            assert_eq!(ons.len(), 4, "block {block}");
            for (i, t) in ons.iter().enumerate() {
                assert!((t - i as f64 * 0.5).abs() < 1e-9, "block {block}: note {i} at {t}");
            }
            assert!(!e.is_playing());
        }
    }

    #[test]
    fn speed_scales_time_without_rebuild() {
        let mut e = engine_with(&quarter_song());
        e.apply(Command::SetSpeed(0.5), &mut |_, _| {});
        e.apply(Command::Play { from: Some(0.0), count_in: None }, &mut |_, _| {});
        let ons: Vec<f64> = collect(&mut e, 0.01, 5.0)
            .into_iter()
            .filter(|(_, m)| matches!(m, MidiMessage::NoteOn { channel: 0, .. }))
            .map(|(t, _)| t)
            .collect();
        assert!((ons[1] - 1.0).abs() < 1e-9);
    }

    #[test]
    fn stop_releases_every_sounding_note() {
        let mut e = engine_with(&quarter_song());
        e.apply(Command::Play { from: Some(0.0), count_in: None }, &mut |_, _| {});
        let mut on = 0i32;
        e.advance(0.25, &mut |_, m| {
            if let MidiMessage::NoteOn { channel: 0, .. } = m {
                on += 1
            }
        });
        let mut offs = 0;
        e.apply(Command::Stop, &mut |_, m| {
            if let MidiMessage::NoteOff { .. } = m {
                offs += 1
            }
        });
        assert_eq!(on, 1);
        assert_eq!(offs, 1);
    }

    #[test]
    fn mute_silences_and_skips() {
        let mut e = engine_with(&quarter_song());
        e.apply(Command::Play { from: Some(0.0), count_in: None }, &mut |_, _| {});
        e.advance(0.1, &mut |_, _| {});
        let mut offs = 0;
        e.apply(Command::SetTracks(Arc::from(vec![false])), &mut |_, m| {
            if let MidiMessage::NoteOff { .. } = m {
                offs += 1
            }
        });
        assert_eq!(offs, 1);
        let ons = collect(&mut e, 0.01, 2.0).into_iter().filter(|(_, m)| matches!(m, MidiMessage::NoteOn { channel: 0, .. })).count();
        assert_eq!(ons, 0);
    }

    #[test]
    fn starting_mid_note_restrikes_it() {
        let mut e = engine_with(&quarter_song());
        let mut ons = 0;
        e.apply(Command::Play { from: Some(0.2), count_in: None }, &mut |_, m| {
            if let MidiMessage::NoteOn { channel: 0, .. } = m {
                ons += 1
            }
        });
        assert_eq!(ons, 1);
    }

    #[test]
    fn loop_wraps_and_keeps_playing() {
        let mut e = engine_with(&quarter_song());
        e.apply(Command::SetLoop(Some((0.0, 1.0))), &mut |_, _| {});
        e.apply(Command::Play { from: Some(0.0), count_in: None }, &mut |_, _| {});
        let ons: Vec<f64> = collect(&mut e, 0.0137, 2.95)
            .into_iter()
            .filter(|(_, m)| matches!(m, MidiMessage::NoteOn { channel: 0, .. }))
            .map(|(t, _)| t)
            .collect();
        assert_eq!(ons.len(), 6);
        assert!((ons[2] - 1.0).abs() < 1e-9);
        assert!(e.is_playing());
    }

    #[test]
    fn each_loop_wrap_counts_one_pass() {
        let mut e = engine_with(&quarter_song());
        assert_eq!(e.shared.loop_passes.load(Ordering::Acquire), 0);
        e.apply(Command::SetLoop(Some((0.0, 1.0))), &mut |_, _| {});
        e.apply(Command::Play { from: Some(0.0), count_in: None }, &mut |_, _| {});
        collect(&mut e, 0.0137, 0.95);
        assert_eq!(e.shared.loop_passes.load(Ordering::Acquire), 0, "first pass not finished yet");
        collect(&mut e, 0.0137, 2.0);
        assert_eq!(e.shared.loop_passes.load(Ordering::Acquire), 2, "wrapped at 1 s and 2 s");
        assert_eq!(e.shared.finished.load(Ordering::Acquire), 0, "looping never finishes");
    }

    #[test]
    fn metronome_volume_scales_click_velocity_live() {
        let mut e = engine_with(&quarter_song());
        e.apply(Command::SetMetronome(true), &mut |_, _| {});
        e.apply(Command::SetMetronomeVolume(0.5), &mut |_, _| {});
        e.apply(Command::Play { from: Some(0.0), count_in: None }, &mut |_, _| {});
        let clicks: Vec<u8> = collect(&mut e, 0.01, 1.2)
            .into_iter()
            .filter_map(|(_, m)| match m {
                MidiMessage::NoteOn { channel: 9, velocity, .. } => Some(velocity),
                _ => None,
            })
            .collect();
        assert_eq!(clicks[0], 55, "accent 110 at half volume");
        e.apply(Command::SetMetronomeVolume(0.0), &mut |_, _| {});
        let silent = collect(&mut e, 0.01, 0.8).into_iter().filter(|(_, m)| matches!(m, MidiMessage::NoteOn { channel: 9, .. })).count();
        assert_eq!(silent, 0, "muted clicks send nothing");
    }

    #[test]
    fn count_in_delays_music() {
        let mut e = engine_with(&quarter_song());
        e.apply(Command::Play { from: Some(0.0), count_in: Some(CountIn { beats: 4, beat_seconds: 0.5 }) }, &mut |_, _| {});
        let evs = collect(&mut e, 0.01, 3.0);
        let clicks: Vec<f64> = evs.iter().filter(|(_, m)| matches!(m, MidiMessage::NoteOn { channel: 9, .. })).map(|(t, _)| *t).collect();
        let first_note = evs.iter().find(|(_, m)| matches!(m, MidiMessage::NoteOn { channel: 0, .. })).unwrap().0;
        assert_eq!(&clicks[..4], &[0.0, 0.5, 1.0, 1.5]);
        assert!((first_note - 2.0).abs() < 1e-9, "{first_note}");
    }
}
