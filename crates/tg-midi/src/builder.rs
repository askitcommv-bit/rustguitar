//! Song -> MIDI event sequence.
//!
//! Port of TuxGuitar's `MidiSequenceParser`, restructured and with these
//! bugs fixed (each is marked `FIX:` below):
//! * grace notes and trills ignored the global transpose setting;
//! * drum tracks were transposed along with everything else;
//! * swing ("triplet feel") tested positions against absolute ticks, so it
//!   swung the wrong notes in measures that don't start on a quarter
//!   (e.g. after a 7/8 bar);
//! * bends: 7-bit pitch wheel with a 2.75 fudge factor (≈3% sharp, stepped);
//!   now 14-bit with an exact 12-semitone range programmed on every channel;
//! * vibrato depth was `(int)(2.75/2) = 1` step of 128 (inaudible) and its
//!   speed followed the tempo; now ±¼ tone at a fixed 5.5 Hz;
//! * dead / palm-muted note lengths were computed from integer-truncated
//!   tempos; now from real time via the tempo map;
//! * slide-in / slide-out (and legato slides) were dropped entirely;
//! * pitch-bend "ramps" used integer division for step width so long
//!   bends finished early; curves are now sampled uniformly.

use crate::message::{MidiMessage, PERCUSSION_CHANNEL, PITCH_BEND_CENTER, bend_range_setup, bend_value, cc};
use crate::router::{Route, Router};
use crate::sequence::{GLOBAL_TRACK, METRONOME_TRACK, NoteSpan, SeqEvent, Sequence};
use crate::tempo_map::TempoMap;
use tg_model::repeats::{PlayedMeasure, playback_order};
use tg_model::{Beat, Duration, HarmonicKind, Note, NoteValue, QUARTER, Slide, Song, Tick, Track, TripletFeel, Voice, WHOLE, velocity};

#[derive(Clone, Debug, Default)]
pub struct BuildOptions {
    /// Global transpose in semitones (not applied to drums).
    pub transpose: i8,
    /// Restrict to an inclusive range of measure indices (loop playback).
    pub range: Option<(usize, usize)>,
}

const METRONOME_ACCENT_KEY: u8 = 76; // Hi Wood Block
const METRONOME_KEY: u8 = 77; // Low Wood Block
const DEAD_NOTE_SECONDS: f64 = 0.045;
const PALM_MUTE_SECONDS: f64 = 0.20;
const VIBRATO_HZ: f64 = 5.5;
const VIBRATO_DEPTH: f64 = 0.5; // semitones peak (= quarter tone each way)
const CURVE_STEP: Tick = QUARTER / 48;

#[derive(Clone, Copy)]
struct Raw {
    tick: Tick,
    track: u16,
    msg: MidiMessage,
}

/// A beat as it occurs on the expanded timeline.
#[derive(Clone, Copy)]
struct PlayedBeat {
    measure: usize,
    beat: usize,
    shift: Tick,
}

/// MIDI key a note plays: open string + fret + track offset + global
/// transpose (drums are never transposed). Shared with the UI so it can map
/// a sounding [`crate::NoteSpan`] back to its string and fret.
pub fn note_key(track: &Track, percussion: bool, string: u8, fret: i32, transpose: i8) -> i32 {
    let open = track.string_value(string).unwrap_or(0) as i32;
    // FIX: drums are never transposed.
    let shift = if percussion { 0 } else { transpose as i32 + track.offset as i32 };
    open + fret + shift
}

pub fn build(song: &Song, opts: &BuildOptions) -> Sequence {
    let order = playback_order(&song.headers, opts.range);
    let tempo_map = TempoMap::from_order(&song.headers, &order);
    let router = Router::new(song);
    let mut b = Builder { song, opts, order: &order, tempo_map: &tempo_map, raw: Vec::new(), notes: Vec::new() };
    b.add_setup(&router);
    b.add_metronome();
    for ti in 0..song.tracks.len() {
        b.add_track(ti, router.route(song.tracks[ti].channel_id));
    }
    let Builder { raw, notes, .. } = b;
    finish(song, order, tempo_map, router, raw, notes)
}

struct Builder<'a> {
    song: &'a Song,
    opts: &'a BuildOptions,
    order: &'a [PlayedMeasure],
    tempo_map: &'a TempoMap,
    raw: Vec<Raw>,
    notes: Vec<(Tick, Tick, u16, u8, u8, u8)>,
}

impl<'a> Builder<'a> {
    fn push(&mut self, tick: Tick, track: u16, msg: MidiMessage) {
        self.raw.push(Raw { tick: tick.max(0), track, msg });
    }

    fn add_setup(&mut self, router: &Router) {
        for (cid, route) in router.iter() {
            let Some(c) = self.song.channel(cid) else { continue };
            let track = self.song.tracks.iter().position(|t| t.channel_id == cid).map(|t| t as u16).unwrap_or(GLOBAL_TRACK);
            let mut chans = vec![route.main];
            if route.effect != route.main {
                chans.push(route.effect);
            }
            for ch in chans {
                for m in bend_range_setup(ch) {
                    self.push(0, track, m);
                }
                let control = |controller, value: u8| MidiMessage::ControlChange { channel: ch, controller, value: value.min(127) };
                if ch != PERCUSSION_CHANNEL {
                    self.push(0, track, control(cc::BANK_SELECT, c.bank.min(127)));
                }
                self.push(0, track, MidiMessage::ProgramChange { channel: ch, program: c.program & 127 });
                self.push(0, track, control(cc::VOLUME, c.volume));
                self.push(0, track, control(cc::BALANCE, c.balance));
                self.push(0, track, control(cc::CHORUS, c.chorus));
                self.push(0, track, control(cc::REVERB, c.reverb));
                self.push(0, track, control(cc::PHASER, c.phaser));
                self.push(0, track, control(cc::TREMOLO, c.tremolo));
                self.push(0, track, control(cc::EXPRESSION, 127));
                self.push(0, track, MidiMessage::PitchBend { channel: ch, value: PITCH_BEND_CENTER });
            }
        }
    }

    fn add_metronome(&mut self) {
        for p in self.order {
            let ts = self.song.headers[p.index].time_signature;
            let len = ts.beat_length();
            for i in 0..ts.numerator as Tick {
                let (key, vel) = if i == 0 { (METRONOME_ACCENT_KEY, 110) } else { (METRONOME_KEY, 85) };
                let t = p.start + i * len;
                self.push(t, METRONOME_TRACK, MidiMessage::NoteOn { channel: PERCUSSION_CHANNEL, key, velocity: vel });
                self.push(t + len / 2, METRONOME_TRACK, MidiMessage::NoteOff { channel: PERCUSSION_CHANNEL, key });
            }
        }
    }

    fn played_beats(&self, track: &Track) -> Vec<PlayedBeat> {
        let mut v = Vec::new();
        for p in self.order {
            let shift = p.shift(&self.song.headers);
            if let Some(m) = track.measures.get(p.index) {
                for bi in 0..m.beats.len() {
                    v.push(PlayedBeat { measure: p.index, beat: bi, shift });
                }
            }
        }
        v
    }

    fn beat(&self, track: &'a Track, pb: PlayedBeat) -> &'a Beat {
        &track.measures[pb.measure].beats[pb.beat]
    }

    fn add_track(&mut self, ti: usize, route: Route) {
        let song = self.song;
        let track = &song.tracks[ti];
        let percussion = song.track_is_percussion(ti);
        let pbs = self.played_beats(track);
        let tid = ti as u16;
        for (j, &pb) in pbs.iter().enumerate() {
            let beat = self.beat(track, pb);
            let strum = self.strum_offsets(track, beat);
            for v in 0..beat.voices.len() {
                let voice = &beat.voices[v];
                if voice.empty || voice.notes.is_empty() {
                    continue;
                }
                let (swing_start, swing_dur) = self.swing(track, pb, v);
                for note in &voice.notes {
                    if note.tied {
                        continue;
                    }
                    self.add_note(tid, track, percussion, route, &pbs, j, v, note, swing_start + pb.shift, swing_dur, &strum);
                }
            }
        }
    }

    fn key_for(&self, track: &Track, percussion: bool, string: u8, fret: i32) -> i32 {
        note_key(track, percussion, string, fret, self.opts.transpose)
    }

    #[allow(clippy::too_many_arguments)]
    fn add_note(
        &mut self,
        tid: u16,
        track: &'a Track,
        percussion: bool,
        route: Route,
        pbs: &[PlayedBeat],
        j: usize,
        v: usize,
        note: &Note,
        start: Tick,
        beat_dur: Tick,
        strum: &[Tick],
    ) {
        let e = &note.effect;
        let mut key = self.key_for(track, percussion, note.string, note.fret as i32);
        let stroke = (note.string as usize).checked_sub(1).and_then(|i| strum.get(i)).copied().unwrap_or(0);
        let mut start = start + stroke;
        let full = self.real_duration(track, pbs, j, v, note, beat_dur);
        let mut dur = (full - stroke).max(1);
        let mut beat_len = (beat_dur - stroke).max(1);
        dur = self.apply_duration_effects(note, start, dur);
        beat_len = beat_len.min(dur);

        let mut velocity = self.velocity(track, pbs, j, v, note, percussion);
        let use_fx = !percussion && e.uses_pitch_bend();
        let ch = if percussion {
            PERCUSSION_CHANNEL
        } else if use_fx {
            route.effect
        } else {
            route.main
        };

        // Fade in (volume swell) on the main channel's expression.
        if e.fade_in {
            let steps = 24;
            for i in 0..=steps {
                let t = start + dur * i / steps;
                let value = (127 * i / steps) as u8;
                self.push(t, tid, MidiMessage::ControlChange { channel: ch, controller: cc::EXPRESSION, value });
            }
            self.push(start + dur, tid, MidiMessage::ControlChange { channel: ch, controller: cc::EXPRESSION, value: 127 });
        }

        // Grace note.
        if let Some(g) = e.grace {
            let glen = g.ticks();
            // FIX: grace notes honour the transpose setting.
            let gkey = self.key_for(track, percussion, note.string, g.fret as i32);
            let gdur = if g.dead { self.seconds_to_ticks(start, DEAD_NOTE_SECONDS).min(glen) } else { glen };
            let gstart = if g.on_beat || start - glen < 0 {
                start += glen;
                dur = (dur - glen).max(1);
                beat_len = (beat_len - glen).max(1);
                start - glen
            } else {
                start - glen
            };
            self.note(tid, ch, gkey, gstart, gdur, g.velocity);
            if g.transition == tg_model::GraceTransition::Hammer {
                velocity = soften(velocity);
            }
        }

        if !percussion && let Some(t) = e.trill {
            let tkey = self.key_for(track, percussion, note.string, t.fret as i32);
            let step = t.duration.ticks().max(QUARTER / 16);
            self.alternate(tid, ch, &[key, tkey], start, dur, step, velocity);
            return;
        }
        if let Some(tp) = e.tremolo_picking {
            let step = tp.duration.ticks().max(QUARTER / 16);
            self.alternate(tid, ch, &[key], start, dur, step, velocity);
            return;
        }

        if use_fx {
            let end = start + dur;
            if let Some(bend) = &e.bend {
                let bend = bend.clone();
                self.curve(tid, ch, start, beat_len, end, move |f| bend.semitones_at(f));
            } else if let Some(bar) = &e.tremolo_bar {
                let bar = bar.clone();
                self.curve(tid, ch, start, beat_len, end, move |f| bar.semitones_at(f));
            } else if let Some(slide) = e.slide {
                self.slide(tid, ch, track, percussion, pbs, j, v, note, key, slide, start, dur);
            } else if e.vibrato {
                self.vibrato(tid, ch, start, end);
            } else if let Some(g) = e.grace
                && g.transition == tg_model::GraceTransition::Bend
            {
                let from = g.fret as f64 - note.fret as f64;
                let glen = g.ticks().min(beat_len);
                self.curve(tid, ch, start, glen, end, move |f| from * (1.0 - f));
            }
        }

        if let Some(h) = e.harmonic
            && !percussion
        {
            let open = self.key_for(track, percussion, note.string, 0);
            let orig = key;
            key = open + h.sounding_offset(note.fret);
            if h.kind == HarmonicKind::Semi {
                self.note(tid, ch, orig, start, dur, velocity);
                velocity = velocity.saturating_sub(velocity::INCREMENT * 2).max(velocity::MIN);
            }
        }

        self.note(tid, ch, key, start, dur, velocity);
    }

    fn note(&mut self, tid: u16, ch: u8, key: i32, start: Tick, dur: Tick, velocity: u8) {
        if !(0..=127).contains(&key) {
            return; // out of MIDI range: drop instead of clamping to a wrong pitch
        }
        let key = key as u8;
        let velocity = velocity.clamp(1, 127);
        let start = start.max(0);
        let end = start + dur.max(1);
        // Note on/off events are generated from the spans in `finish`,
        // after overlapping notes of the same key are resolved.
        self.notes.push((start, end, tid, ch, key, velocity));
    }

    #[allow(clippy::too_many_arguments)]
    fn alternate(&mut self, tid: u16, ch: u8, keys: &[i32], start: Tick, dur: Tick, step: Tick, velocity: u8) {
        let end = start + dur;
        let mut t = start;
        let mut i = 0;
        while t < end {
            let len = step.min(end - t);
            if len < step / 4 && i > 0 {
                break;
            }
            self.note(tid, ch, keys[i % keys.len()], t, len, velocity);
            t += step;
            i += 1;
        }
    }

    /// Sample a pitch curve over `[start, start+len]`, hold it, then reset at `reset_at`.
    fn curve(&mut self, tid: u16, ch: u8, start: Tick, len: Tick, reset_at: Tick, f: impl Fn(f64) -> f64) {
        let len = len.max(1);
        let steps = (len / CURVE_STEP).clamp(2, 512);
        let mut last = None;
        for i in 0..=steps {
            let frac = i as f64 / steps as f64;
            let value = bend_value(f(frac));
            if last != Some(value) {
                self.push(start + len * i / steps, tid, MidiMessage::PitchBend { channel: ch, value });
                last = Some(value);
            }
        }
        self.push(reset_at, tid, MidiMessage::PitchBend { channel: ch, value: PITCH_BEND_CENTER });
    }

    fn vibrato(&mut self, tid: u16, ch: u8, start: Tick, end: Tick) {
        let t0 = self.tempo_map.seconds_at(start);
        let t1 = self.tempo_map.seconds_at(end);
        let step = 1.0 / (VIBRATO_HZ * 12.0);
        let mut t = t0;
        let mut last = None;
        while t < t1 {
            let phase = (t - t0) * VIBRATO_HZ * std::f64::consts::TAU;
            // ease in over the first vibrato cycle
            let depth = VIBRATO_DEPTH * ((t - t0) * VIBRATO_HZ).min(1.0);
            let value = bend_value(phase.sin() * depth);
            if last != Some(value) {
                self.push(self.tempo_map.tick_at(t), tid, MidiMessage::PitchBend { channel: ch, value });
                last = Some(value);
            }
            t += step;
        }
        self.push(end, tid, MidiMessage::PitchBend { channel: ch, value: PITCH_BEND_CENTER });
    }

    #[allow(clippy::too_many_arguments)]
    fn slide(
        &mut self,
        tid: u16,
        ch: u8,
        track: &'a Track,
        percussion: bool,
        pbs: &[PlayedBeat],
        j: usize,
        v: usize,
        note: &Note,
        key: i32,
        slide: Slide,
        start: Tick,
        dur: Tick,
    ) {
        let end = start + dur;
        match slide {
            Slide::Shift | Slide::Legato => {
                if let Some((pb, next)) = self.next_note(track, pbs, j, v, note.string) {
                    let nkey = self.key_for(track, percussion, next.string, next.fret as i32);
                    let target = (nkey - key) as f64;
                    let next_start = self.beat(track, pb).start + pb.shift;
                    let span = (next_start - start).max(1);
                    let glide_from = start + span / 2;
                    self.push(start, tid, MidiMessage::PitchBend { channel: ch, value: PITCH_BEND_CENTER });
                    self.curve(tid, ch, glide_from, span - span / 2, next_start, move |f| target * f);
                } else {
                    self.push(end, tid, MidiMessage::PitchBend { channel: ch, value: PITCH_BEND_CENTER });
                }
            }
            Slide::InFromBelow | Slide::InFromAbove => {
                let from = if slide == Slide::InFromBelow { -4.0 } else { 4.0 };
                let len = (dur / 4).clamp(1, QUARTER / 4);
                self.curve(tid, ch, start, len, end, move |f| from * (1.0 - f));
            }
            Slide::OutDownward | Slide::OutUpward => {
                let to = if slide == Slide::OutDownward { -7.0 } else { 7.0 };
                let len = (dur / 2).max(1);
                self.push(start, tid, MidiMessage::PitchBend { channel: ch, value: PITCH_BEND_CENTER });
                self.curve(tid, ch, end - len, len, end, move |f| to * f * f);
            }
        }
    }

    /// Swing: returns (score start, length) after applying the measure's triplet feel.
    fn swing(&self, track: &Track, pb: PlayedBeat, v: usize) -> (Tick, Tick) {
        let header = &self.song.headers[pb.measure];
        let m = &track.measures[pb.measure];
        let beat = &m.beats[pb.beat];
        let voice = &beat.voices[v];
        let start = beat.start;
        let dur = voice.duration.ticks();
        let (unit, value) = match header.triplet_feel {
            TripletFeel::None => return (start, dur),
            TripletFeel::Eighth => (QUARTER, NoteValue::Eighth),
            TripletFeel::Sixteenth => (QUARTER / 2, NoteValue::Sixteenth),
        };
        let plain = Duration::new(value);
        if voice.duration != plain {
            return (start, dur);
        }
        // FIX: positions relative to the measure, not the song.
        let offset = start - header.start;
        let is_plain = |vv: &Voice| vv.duration == plain;
        let triplet = plain.with_division(tg_model::Division::TRIPLET).ticks();
        if offset % unit == 0 {
            let next = m.beats[pb.beat + 1..].iter().find(|b| !b.voices[v].empty);
            if next.is_none_or(|n| n.start > start + dur || is_plain(&n.voices[v])) {
                return (start, triplet * 2);
            }
        } else if offset % (unit / 2) == 0 {
            let prev = m.beats[..pb.beat].iter().rev().find(|b| !b.voices[v].empty);
            if prev.is_none_or(|p| p.start < start - dur || is_plain(&p.voices[v])) {
                return (start - dur + triplet * 2, triplet);
            }
        }
        (start, dur)
    }

    /// Note length including ties and let-ring, in ticks.
    #[allow(clippy::too_many_arguments)]
    fn real_duration(&self, track: &'a Track, pbs: &[PlayedBeat], j: usize, v: usize, note: &Note, beat_dur: Tick) -> Tick {
        let first = pbs[j];
        let start = self.beat(track, first).start + first.shift;
        let mut end = start + beat_dur;
        let mut let_ring = note.effect.let_ring;
        let ring_limit = start + 2 * WHOLE;
        for &pb in &pbs[j + 1..] {
            let b = self.beat(track, pb);
            let voice = &b.voices[v];
            if voice.empty {
                continue;
            }
            let bstart = b.start + pb.shift;
            if voice.notes.is_empty() {
                break; // rest ends ties and let-ring
            }
            if let Some(n) = voice.note_on_string(note.string) {
                if n.tied {
                    end = bstart + voice.duration.ticks();
                    let_ring = n.effect.let_ring;
                    continue;
                }
                if let_ring {
                    end = end.max(bstart);
                }
                break;
            }
            if !let_ring {
                break; // a tie must be the very next note in this voice
            }
            let chain_continues = voice.notes.iter().any(|n| n.effect.let_ring);
            end = bstart + voice.duration.ticks();
            if !chain_continues || end >= ring_limit {
                break;
            }
        }
        (end - start).max(1)
    }

    fn apply_duration_effects(&self, note: &Note, start: Tick, dur: Tick) -> Tick {
        let e = &note.effect;
        if e.dead_note {
            return self.seconds_to_ticks(start, DEAD_NOTE_SECONDS).min(dur);
        }
        if e.palm_mute {
            return self.seconds_to_ticks(start, PALM_MUTE_SECONDS).min(dur);
        }
        if e.staccato {
            return (dur / 2).max(1);
        }
        dur
    }

    fn seconds_to_ticks(&self, at: Tick, seconds: f64) -> Tick {
        self.tempo_map.ticks_for_duration(at, seconds).max(1)
    }

    fn velocity(&self, track: &'a Track, pbs: &[PlayedBeat], j: usize, v: usize, note: &Note, percussion: bool) -> u8 {
        let e = &note.effect;
        let mut vel = note.velocity as i32;
        if !percussion
            && let Some(prev) = self.prev_note(track, pbs, j, v, note.string)
            && (prev.effect.hammer || prev.effect.slide == Some(Slide::Legato))
        {
            vel = soften(vel as u8) as i32;
        }
        let inc = velocity::INCREMENT as i32;
        if e.ghost_note {
            vel -= inc;
        } else if e.accentuated {
            vel += inc;
        } else if e.heavy_accentuated {
            vel += inc * 2;
        }
        if e.dead_note {
            vel -= inc / 2;
        }
        vel.clamp(velocity::MIN as i32, 127) as u8
    }

    fn prev_note(&self, track: &'a Track, pbs: &[PlayedBeat], j: usize, v: usize, string: u8) -> Option<&'a Note> {
        for &pb in pbs[..j].iter().rev() {
            let voice = &self.beat(track, pb).voices[v];
            if voice.empty {
                continue;
            }
            return voice.note_on_string(string);
        }
        None
    }

    fn next_note(&self, track: &'a Track, pbs: &[PlayedBeat], j: usize, v: usize, string: u8) -> Option<(PlayedBeat, &'a Note)> {
        for &pb in &pbs[j + 1..] {
            let voice = &self.beat(track, pb).voices[v];
            if voice.empty {
                continue;
            }
            return voice.note_on_string(string).map(|n| (pb, n));
        }
        None
    }

    /// Per-string start offsets for strummed beats.
    fn strum_offsets(&self, track: &Track, beat: &Beat) -> Vec<Tick> {
        let n = track.strings.len();
        let mut out = vec![0; n];
        let dir = beat.stroke.direction;
        if dir == tg_model::StrokeDirection::None || beat.stroke.value == 0 {
            return out;
        }
        let shortest = beat.voices.iter().filter(|v| !v.empty).map(|v| v.duration.ticks().min(QUARTER)).min().unwrap_or(0);
        let inc = shortest / 8 * 4 / beat.stroke.value as Tick;
        let mut used = vec![false; n];
        for note in beat.notes() {
            if !note.tied && (note.string as usize) >= 1 && (note.string as usize) <= n {
                used[note.string as usize - 1] = true;
            }
        }
        let mut offset = 0;
        for i in 0..n {
            // Down strum hits the low strings (highest string numbers) first.
            let idx = if dir == tg_model::StrokeDirection::Down { n - 1 - i } else { i };
            if used[idx] {
                out[idx] = offset;
                offset += inc;
            }
        }
        out
    }
}

fn soften(v: u8) -> u8 {
    ((v as u32 * 3) / 4).max(velocity::MIN as u32) as u8
}

fn finish(
    song: &Song,
    order: Vec<PlayedMeasure>,
    tempo_map: TempoMap,
    router: Router,
    mut raw: Vec<Raw>,
    mut notes: Vec<(Tick, Tick, u16, u8, u8, u8)>,
) -> Sequence {
    // FIX: two notes on the same MIDI channel and key that overlap (e.g. a
    // let-ring note re-struck, or two tracks sharing a sound) used to
    // produce on-on-off-off, so the first note-off silenced the second note
    // early, or a note got stuck. Truncate the earlier note instead.
    // Identical starts are merged into one note (longest, loudest).
    notes.sort_by_key(|n| (n.3, n.4, n.0));
    let mut resolved: Vec<(Tick, Tick, u16, u8, u8, u8)> = Vec::with_capacity(notes.len());
    for cur in notes {
        if let Some(prev) = resolved.last_mut()
            && prev.3 == cur.3
            && prev.4 == cur.4
            && prev.1 > cur.0
        {
            if prev.0 == cur.0 {
                prev.1 = prev.1.max(cur.1);
                prev.5 = prev.5.max(cur.5);
                continue;
            }
            prev.1 = cur.0;
        }
        resolved.push(cur);
    }
    let notes = resolved;
    for &(start, end, track, channel, key, velocity) in &notes {
        raw.push(Raw { tick: start, track, msg: MidiMessage::NoteOn { channel, key, velocity } });
        raw.push(Raw { tick: end, track, msg: MidiMessage::NoteOff { channel, key } });
    }
    raw.sort_by_key(|r| (r.tick, r.msg.priority()));
    let events: Vec<SeqEvent> =
        raw.iter().map(|r| SeqEvent { tick: r.tick, time: tempo_map.seconds_at(r.tick), track: r.track, msg: r.msg }).collect();
    let mut spans: Vec<NoteSpan> = notes
        .into_iter()
        .map(|(s, e, track, channel, key, velocity)| NoteSpan {
            tick: s,
            end_tick: e,
            start: tempo_map.seconds_at(s),
            end: tempo_map.seconds_at(e),
            track,
            channel,
            key,
            velocity,
        })
        .collect();
    spans.sort_by(|a, b| a.start.total_cmp(&b.start));
    let length_ticks = order.last().map(|p| p.start + song.headers[p.index].length()).unwrap_or(0);
    let length_seconds = tempo_map.seconds_at(length_ticks);
    Sequence { events, notes: spans, length_ticks, length_seconds, tempo_map, order, router, track_count: song.tracks.len() }
}
