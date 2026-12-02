//! A fully expanded, time-stamped performance of a song.

use crate::message::MidiMessage;
use crate::router::Router;
use crate::tempo_map::TempoMap;
use tg_model::repeats::{PlayedMeasure, locate};
use tg_model::{MeasureHeader, Tick};

/// Track id used for the click track.
pub const METRONOME_TRACK: u16 = u16::MAX - 1;
/// Track id for events not owned by a song track.
pub const GLOBAL_TRACK: u16 = u16::MAX;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeqEvent {
    /// Position on the expanded timeline.
    pub tick: Tick,
    /// Seconds from the start of the sequence at 100% speed.
    pub time: f64,
    pub track: u16,
    pub msg: MidiMessage,
}

/// A sounding note (used to re-trigger notes when playback starts mid-note,
/// and by visualisations such as the fretboard).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoteSpan {
    pub tick: Tick,
    pub end_tick: Tick,
    pub start: f64,
    pub end: f64,
    pub track: u16,
    pub channel: u8,
    pub key: u8,
    pub velocity: u8,
}

#[derive(Clone, Debug, Default)]
pub struct Sequence {
    /// Sorted by (tick, release-before-attack priority).
    pub events: Vec<SeqEvent>,
    /// Sorted by start time.
    pub notes: Vec<NoteSpan>,
    pub length_ticks: Tick,
    pub length_seconds: f64,
    pub tempo_map: TempoMap,
    pub order: Vec<PlayedMeasure>,
    pub router: Router,
    pub track_count: usize,
}

impl Sequence {
    /// Index of the first event at or after `seconds`.
    pub fn event_index_at(&self, seconds: f64) -> usize {
        self.events.partition_point(|e| e.time < seconds)
    }

    /// Controller/program/pitch-bend state at `seconds`, for chasing after a
    /// seek. Returns the last value of every (channel, controller) pair, plus
    /// program and bend per channel, in an order that is safe to replay.
    /// TuxGuitar simply reset the synth on seek, so a jump past a tempo-
    /// independent mixer change, a bend or a fade-in left channels wrong.
    pub fn chase_state(&self, seconds: f64) -> Vec<MidiMessage> {
        let end = self.event_index_at(seconds);
        let mut ccs: Vec<Option<u8>> = vec![None; 16 * 128];
        let mut programs: [Option<u8>; 16] = [None; 16];
        let mut bends: [Option<u16>; 16] = [None; 16];
        let mut rpn_setup = [false; 16];
        for e in &self.events[..end] {
            match e.msg {
                MidiMessage::ControlChange { channel, controller, value } => {
                    let c = channel as usize & 15;
                    if matches!(controller, 100 | 101 | 6 | 38) {
                        rpn_setup[c] = true;
                    } else {
                        ccs[c * 128 + controller as usize] = Some(value);
                    }
                }
                MidiMessage::ProgramChange { channel, program } => programs[channel as usize & 15] = Some(program),
                MidiMessage::PitchBend { channel, value } => bends[channel as usize & 15] = Some(value),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for ch in 0..16u8 {
            let c = ch as usize;
            if rpn_setup[c] {
                out.extend(crate::message::bend_range_setup(ch));
            }
            if let Some(v) = ccs[c * 128] {
                out.push(MidiMessage::ControlChange { channel: ch, controller: 0, value: v });
            }
            if let Some(p) = programs[c] {
                out.push(MidiMessage::ProgramChange { channel: ch, program: p });
            }
            for controller in 1..128u8 {
                if let Some(value) = ccs[c * 128 + controller as usize] {
                    out.push(MidiMessage::ControlChange { channel: ch, controller, value });
                }
            }
            if let Some(v) = bends[c] {
                out.push(MidiMessage::PitchBend { channel: ch, value: v });
            }
        }
        out
    }

    /// Notes sounding at `seconds` that started before it (to re-trigger
    /// when starting playback in the middle of a long note).
    pub fn notes_sounding_at(&self, seconds: f64) -> impl Iterator<Item = &NoteSpan> {
        let end = self.notes.partition_point(|n| n.start < seconds);
        self.notes[..end].iter().filter(move |n| n.end > seconds && n.start < seconds)
    }

    /// Expanded tick -> (index into `order`, score tick).
    pub fn locate(&self, headers: &[MeasureHeader], tick: Tick) -> Option<(usize, Tick)> {
        locate(&self.order, headers, tick)
    }

    /// Score position -> expanded tick. Picks the occurrence of `measure`
    /// at or after `near` (wrapping to the first occurrence).
    pub fn expanded_tick(&self, headers: &[MeasureHeader], measure: usize, score_tick: Tick, near: Tick) -> Option<Tick> {
        let mut first = None;
        for p in &self.order {
            if p.index == measure {
                let t = score_tick + p.shift(headers);
                if first.is_none() {
                    first = Some(t);
                }
                if p.start + headers[p.index].length() > near {
                    return Some(t);
                }
            }
        }
        first
    }
}
