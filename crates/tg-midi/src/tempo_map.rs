//! Exact tick <-> seconds conversion on the expanded (played) timeline.
//!
//! TuxGuitar's sequencer advanced its tick counter by
//! `round(ticks_elapsed_in_10ms)` on every timer wake-up, so the rounding
//! error accumulated (at 120 BPM: 19.2 ticks per wake, rounded to 19 —
//! playback ran ~1% slow and drifted against a metronome/backing track).
//! Here every event gets an absolute time computed once from this map, and
//! the player schedules against absolute times, so there is no drift.

use tg_model::repeats::PlayedMeasure;
use tg_model::{MeasureHeader, Tick};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Segment {
    tick: Tick,
    seconds: f64,
    sec_per_tick: f64,
    usq: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TempoMap {
    segments: Vec<Segment>,
}

impl TempoMap {
    pub fn from_order(headers: &[MeasureHeader], order: &[PlayedMeasure]) -> Self {
        let mut segments: Vec<Segment> = Vec::new();
        for p in order {
            let h = &headers[p.index];
            let spt = h.tempo.seconds_per_tick();
            if segments.last().map(|s| (s.sec_per_tick - spt).abs() > 1e-15).unwrap_or(true) {
                let seconds = match segments.last() {
                    Some(s) => s.seconds + (p.start - s.tick) as f64 * s.sec_per_tick,
                    None => 0.0,
                };
                segments.push(Segment { tick: p.start, seconds, sec_per_tick: spt, usq: h.tempo.usq() });
            }
        }
        if segments.is_empty() {
            let t = tg_model::Tempo::default();
            segments.push(Segment { tick: 0, seconds: 0.0, sec_per_tick: t.seconds_per_tick(), usq: t.usq() });
        }
        TempoMap { segments }
    }

    pub fn constant(tempo: tg_model::Tempo) -> Self {
        TempoMap { segments: vec![Segment { tick: 0, seconds: 0.0, sec_per_tick: tempo.seconds_per_tick(), usq: tempo.usq() }] }
    }

    fn segment_for_tick(&self, tick: Tick) -> &Segment {
        let i = match self.segments.binary_search_by_key(&tick, |s| s.tick) {
            Ok(i) => i,
            Err(0) => 0,
            Err(i) => i - 1,
        };
        &self.segments[i]
    }

    pub fn seconds_at(&self, tick: Tick) -> f64 {
        let s = self.segment_for_tick(tick);
        s.seconds + (tick - s.tick) as f64 * s.sec_per_tick
    }

    pub fn tick_at(&self, seconds: f64) -> Tick {
        let i = match self.segments.binary_search_by(|s| s.seconds.partial_cmp(&seconds).unwrap_or(std::cmp::Ordering::Less)) {
            Ok(i) => i,
            Err(0) => 0,
            Err(i) => i - 1,
        };
        let s = &self.segments[i];
        s.tick + ((seconds - s.seconds) / s.sec_per_tick).round() as Tick
    }

    /// Microseconds per quarter at a tick.
    pub fn usq_at(&self, tick: Tick) -> u32 {
        self.segment_for_tick(tick).usq
    }

    /// Ticks covering `seconds` of real time starting at `tick`.
    pub fn ticks_for_duration(&self, tick: Tick, seconds: f64) -> Tick {
        self.tick_at(self.seconds_at(tick) + seconds) - tick
    }

    /// (tick, usq) tempo changes, for MIDI export.
    pub fn changes(&self) -> impl Iterator<Item = (Tick, u32)> + '_ {
        self.segments.iter().map(|s| (s.tick, s.usq))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_model::repeats::playback_order;
    use tg_model::{QUARTER, Tempo};

    #[test]
    fn two_tempos() {
        let mut headers = vec![MeasureHeader::default(), MeasureHeader::default()];
        headers[1].start = headers[0].length();
        headers[1].tempo = Tempo::quarter(60.0);
        let order = playback_order(&headers, None);
        let map = TempoMap::from_order(&headers, &order);
        // 4 quarters at 120 = 2s, then 1 quarter at 60 = 1s
        assert!((map.seconds_at(4 * QUARTER) - 2.0).abs() < 1e-9);
        assert!((map.seconds_at(5 * QUARTER) - 3.0).abs() < 1e-9);
        assert_eq!(map.tick_at(3.0), 5 * QUARTER);
    }
}
