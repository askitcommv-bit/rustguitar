//! Expansion of repeats and alternate endings into a linear playback order.
//!
//! Fixes relative to TuxGuitar's `MidiRepeatController`:
//! * It kept repeating while *any* alternate ending was active
//!   (`repeatNumber < close || repeatAlternative > 0`), and tested endings
//!   with `1 << repeatNumber`, which wraps after 32 passes in Java. Some
//!   ending layouts therefore never terminated and froze the player. Here a
//!   jump back only happens while passes remain or a later ending still
//!   needs to be played, and a hard cap bounds the expansion.
//! * Loop ranges are handled by the same code path instead of a second set
//!   of special cases.

use crate::song::MeasureHeader;
use crate::time::Tick;

/// One measure as it occurs on the expanded (played) timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayedMeasure {
    /// Index into `Song::headers`.
    pub index: usize,
    /// Start on the expanded timeline.
    pub start: Tick,
    /// Which pass through the enclosing repeat this is (0-based).
    pub pass: u8,
}

impl PlayedMeasure {
    /// Offset to add to a score position inside this measure to get the
    /// expanded-timeline position.
    pub fn shift(&self, headers: &[MeasureHeader]) -> Tick {
        self.start - headers[self.index].start
    }
}

const MAX_PASSES: u32 = 16;

/// Compute the playback order of all measures, or only of `range`
/// (inclusive measure indices) when looping a selection.
pub fn playback_order(headers: &[MeasureHeader], range: Option<(usize, usize)>) -> Vec<PlayedMeasure> {
    let n = headers.len();
    let mut out = Vec::new();
    if n == 0 {
        return out;
    }
    let (first, last) = match range {
        Some((a, b)) => (a.min(n - 1), b.min(n - 1).max(a.min(n - 1))),
        None => (0, n - 1),
    };

    let cap = n.saturating_mul(MAX_PASSES as usize + 1).max(n);
    let mut i = first;
    let mut section_start = first;
    let mut pass: u32 = 0;
    let mut alt_mask: u16 = 0;
    let mut furthest: Option<usize> = None;
    let mut pos: Tick = 0;

    while i <= last && out.len() < cap {
        let h = &headers[i];
        if h.repeat_open {
            section_start = i;
            alt_mask = 0;
            if furthest.is_none_or(|f| i > f) {
                pass = 0;
            }
        }
        if h.repeat_alternative != 0 {
            alt_mask = h.repeat_alternative;
        }
        let play = alt_mask == 0 || pass >= 16 || alt_mask & (1u16 << pass) != 0;
        if play {
            out.push(PlayedMeasure { index: i, start: pos, pass: pass.min(255) as u8 });
            pos += h.length();
            furthest = Some(furthest.map_or(i, |f| f.max(i)));
        }

        let mut jumped = false;
        if play && h.repeat_close > 0 {
            // A close at the end of a loop range is ignored unless its repeat
            // also opens inside the range (otherwise we'd jump out of it).
            let open_inside = section_start >= first && headers[section_start].repeat_open;
            let at_loop_end = range.is_some() && i == last && !open_inside;
            let passes_left = pass < h.repeat_close as u32;
            let later_ending = alt_mask != 0 && later_ending_needs_pass(headers, i, last, pass + 1);
            if !at_loop_end && (passes_left || later_ending) && pass + 1 < MAX_PASSES {
                pass += 1;
                i = section_start;
                alt_mask = 0;
                jumped = true;
            }
        }
        if !jumped {
            if h.repeat_close > 0 {
                alt_mask = 0;
            }
            i += 1;
        }
    }
    out
}

/// Does an alternate ending after `from` (before the next repeat open) need
/// the given pass number?
fn later_ending_needs_pass(headers: &[MeasureHeader], from: usize, last: usize, pass: u32) -> bool {
    if pass >= 16 {
        return false;
    }
    for h in headers.iter().take(last + 1).skip(from + 1) {
        if h.repeat_open {
            break;
        }
        if h.repeat_alternative & (1u16 << pass) != 0 {
            return true;
        }
    }
    false
}

/// Map a position on the expanded timeline back to (played measure, score tick).
pub fn locate(order: &[PlayedMeasure], headers: &[MeasureHeader], t: Tick) -> Option<(usize, Tick)> {
    if order.is_empty() {
        return None;
    }
    let k = match order.binary_search_by_key(&t, |p| p.start) {
        Ok(k) => k,
        Err(0) => 0,
        Err(k) => k - 1,
    };
    let p = order[k];
    Some((k, t - p.shift(headers)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(n: usize) -> Vec<MeasureHeader> {
        let mut v: Vec<MeasureHeader> = (0..n).map(|_| MeasureHeader::default()).collect();
        let mut pos = 0;
        for h in &mut v {
            h.start = pos;
            pos += h.length();
        }
        v
    }

    fn idx(order: &[PlayedMeasure]) -> Vec<usize> {
        order.iter().map(|p| p.index).collect()
    }

    #[test]
    fn simple_repeat() {
        let mut h = headers(4);
        h[1].repeat_open = true;
        h[2].repeat_close = 1;
        assert_eq!(idx(&playback_order(&h, None)), vec![0, 1, 2, 1, 2, 3]);
    }

    #[test]
    fn implicit_open_at_start() {
        let mut h = headers(3);
        h[1].repeat_close = 2;
        assert_eq!(idx(&playback_order(&h, None)), vec![0, 1, 0, 1, 0, 1, 2]);
    }

    #[test]
    fn two_endings() {
        let mut h = headers(6);
        h[0].repeat_open = true;
        h[3].repeat_alternative = 0b01;
        h[3].repeat_close = 1;
        h[4].repeat_alternative = 0b10;
        assert_eq!(idx(&playback_order(&h, None)), vec![0, 1, 2, 3, 0, 1, 2, 4, 5]);
    }

    #[test]
    fn three_endings_with_shared_first() {
        let mut h = headers(6);
        h[0].repeat_open = true;
        h[2].repeat_alternative = 0b011;
        h[2].repeat_close = 2;
        h[3].repeat_alternative = 0b100;
        assert_eq!(idx(&playback_order(&h, None)), vec![0, 1, 2, 0, 1, 2, 0, 1, 3, 4, 5]);
    }

    #[test]
    fn endings_with_too_small_close_count_still_terminate() {
        // GP files sometimes say close=1 but provide three endings.
        let mut h = headers(5);
        h[0].repeat_open = true;
        h[1].repeat_alternative = 0b001;
        h[1].repeat_close = 1;
        h[2].repeat_alternative = 0b010;
        h[2].repeat_close = 1;
        h[3].repeat_alternative = 0b100;
        assert_eq!(idx(&playback_order(&h, None)), vec![0, 1, 0, 2, 0, 3, 4]);
    }

    #[test]
    fn malformed_endings_cannot_hang() {
        let mut h = headers(3);
        h[0].repeat_open = true;
        h[1].repeat_alternative = 0xFFFF;
        h[1].repeat_close = 200;
        let order = playback_order(&h, None);
        assert!(order.len() <= 3 * 17);
        assert_eq!(*idx(&order).last().unwrap(), 2);
    }

    #[test]
    fn loop_range() {
        let mut h = headers(5);
        h[1].repeat_open = true;
        h[2].repeat_close = 1;
        assert_eq!(idx(&playback_order(&h, Some((1, 3)))), vec![1, 2, 1, 2, 3]);
        // close at end of range whose open lies before the range is ignored
        assert_eq!(idx(&playback_order(&h, Some((2, 2)))), vec![2]);
    }

    #[test]
    fn timeline_positions_are_contiguous() {
        let mut h = headers(3);
        h[1].repeat_close = 1;
        let order = playback_order(&h, None);
        for w in order.windows(2) {
            assert_eq!(w[1].start, w[0].start + h[w[0].index].length());
        }
        let (k, tick) = locate(&order, &h, order[2].start + 10).unwrap();
        assert_eq!(k, 2);
        assert_eq!(tick, h[0].start + 10);
    }
}
