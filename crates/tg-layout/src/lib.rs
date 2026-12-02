//! Page layout of one track: measures flowed into systems (lines), with
//! beat x-positions and the vertical metrics of the notation and tab staves.
//!
//! Layout is pure geometry (no drawing), computed once per song/size change
//! and cached by the UI. Drawing only walks the systems that intersect the
//! viewport, so very long scores scroll at full frame rate. (TuxGuitar laid
//! out and painted the whole score on every repaint.)

use tg_model::{QUARTER, Song, Tick};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutOptions {
    pub width: f32,
    pub zoom: f32,
    pub show_notation: bool,
    pub show_tab: bool,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        LayoutOptions { width: 1000.0, zoom: 1.0, show_notation: true, show_tab: true }
    }
}

/// Vertical metrics of a system (relative to the system's top), already zoomed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub zoom: f32,
    pub margin_x: f32,
    /// Distance between notation staff lines.
    pub staff_gap: f32,
    /// Distance between tab lines.
    pub tab_gap: f32,
    /// Top line of the notation staff (if shown).
    pub notation_top: f32,
    /// Top line of the tab staff (if shown).
    pub tab_top: f32,
    /// y of the effect lane above the tab (bends, P.M., let ring...).
    pub effects_y: f32,
    /// y for rhythm stems drawn under the tab when notation is hidden.
    pub rhythm_y: f32,
    pub system_height: f32,
    pub strings: usize,
    pub show_notation: bool,
    pub show_tab: bool,
}

impl Metrics {
    pub fn string_y(&self, string: u8) -> f32 {
        self.tab_top + (string.max(1) - 1) as f32 * self.tab_gap
    }

    pub fn tab_bottom(&self) -> f32 {
        self.tab_top + (self.strings.max(1) - 1) as f32 * self.tab_gap
    }

    /// y of a diatonic step on the notation staff: step 0 = bottom line,
    /// each step = half a staff gap upward.
    pub fn staff_step_y(&self, step: i32) -> f32 {
        self.notation_top + 4.0 * self.staff_gap - step as f32 * self.staff_gap / 2.0
    }

    /// Top and bottom of the staves area (for highlighting a measure).
    pub fn content_range(&self) -> (f32, f32) {
        let top = if self.show_notation { self.notation_top } else { self.tab_top };
        let bottom = if self.show_tab { self.tab_bottom() } else { self.notation_top + 4.0 * self.staff_gap };
        (top, bottom)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeasureLayout {
    pub index: usize,
    pub x: f32,
    pub width: f32,
    /// x where the first beat area starts (after clef/key/time signature).
    pub content_x: f32,
    /// One entry per beat of the measure, in beat order.
    pub beat_x: Vec<f32>,
    pub show_clef: bool,
    pub show_key: bool,
    pub show_time: bool,
}

impl MeasureLayout {
    pub fn right(&self) -> f32 {
        self.x + self.width
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SystemLayout {
    pub y: f32,
    pub measures: Vec<MeasureLayout>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub options: LayoutOptions,
    pub metrics: Metrics,
    pub systems: Vec<SystemLayout>,
    pub height: f32,
    /// measure index -> (system, position in system)
    index: Vec<(usize, usize)>,
}

/// Natural horizontal space for a beat lasting `d` ticks.
fn beat_space(d: Tick, zoom: f32) -> f32 {
    let q = (d.max(1) as f32) / QUARTER as f32;
    (36.0 + 13.0 * q.log2()).max(16.0) * zoom
}

const CLEF_W: f32 = 30.0;
const TIME_W: f32 = 22.0;
const KEY_W: f32 = 8.0;
const MEASURE_PAD: f32 = 12.0;

pub fn layout_track(song: &Song, track: usize, opts: LayoutOptions) -> Layout {
    let z = opts.zoom.clamp(0.25, 4.0);
    let strings = song.tracks.get(track).map(|t| t.strings.len()).unwrap_or(6).max(1);
    let staff_gap = 8.0 * z;
    let tab_gap = 11.0 * z;
    let mut y = 26.0 * z; // measure numbers, tempo, markers
    let notation_top = y + if opts.show_notation { 24.0 * z } else { 0.0 };
    if opts.show_notation {
        y = notation_top + 4.0 * staff_gap + 34.0 * z;
    }
    let effects_y = y + 4.0 * z;
    let tab_top = if opts.show_tab { y + 20.0 * z } else { y };
    if opts.show_tab {
        y = tab_top + (strings - 1) as f32 * tab_gap;
    }
    let rhythm_y = y + 10.0 * z;
    let system_height = y + if opts.show_notation { 26.0 * z } else { 40.0 * z };
    let metrics = Metrics {
        zoom: z,
        margin_x: 16.0 * z,
        staff_gap,
        tab_gap,
        notation_top,
        tab_top,
        effects_y,
        rhythm_y,
        system_height,
        strings,
        show_notation: opts.show_notation,
        show_tab: opts.show_tab,
    };

    let Some(t) = song.tracks.get(track) else {
        return Layout { options: opts, metrics, systems: Vec::new(), height: 0.0, index: Vec::new() };
    };
    let avail = (opts.width - 2.0 * metrics.margin_x).max(200.0 * z);

    // Natural widths. `fixed` = non-stretchable header part.
    struct Natural {
        fixed_first: f32,
        fixed: f32,
        beats: Vec<f32>,
        show_key: bool,
        show_time: bool,
    }
    let mut naturals = Vec::with_capacity(song.headers.len());
    for (mi, h) in song.headers.iter().enumerate() {
        let m = &t.measures[mi];
        let prev_h = mi.checked_sub(1).map(|p| &song.headers[p]);
        let prev_m = mi.checked_sub(1).map(|p| &t.measures[p]);
        let show_time = prev_h.is_none_or(|p| p.time_signature != h.time_signature);
        let show_key = prev_m.is_none_or(|p| p.key_signature != m.key_signature) && m.key_signature != 0;
        let key_w = m.key_signature.unsigned_abs() as f32 * KEY_W * z;
        let mut fixed = MEASURE_PAD * z;
        if show_time {
            fixed += TIME_W * z;
        }
        if show_key {
            fixed += key_w;
        }
        if h.repeat_open {
            fixed += 8.0 * z;
        }
        let fixed_first = MEASURE_PAD * z
            + if opts.show_notation { CLEF_W * z + key_w } else { 14.0 * z }
            + if show_time { TIME_W * z } else { 0.0 }
            + if h.repeat_open { 8.0 * z } else { 0.0 };
        let mut beats = Vec::with_capacity(m.beats.len());
        for (bi, b) in m.beats.iter().enumerate() {
            let next = m.beats.get(bi + 1).map(|n| n.start).unwrap_or(h.end());
            let mut w = beat_space(next - b.start, z);
            let two_digit = b.notes().any(|n| n.fret >= 10);
            if two_digit {
                w = w.max(22.0 * z);
            }
            beats.push(w);
        }
        if beats.is_empty() {
            beats.push(beat_space(h.length(), z));
        }
        naturals.push(Natural { fixed_first, fixed, beats, show_key, show_time });
    }

    // Greedy line breaking.
    let mut lines: Vec<Vec<usize>> = Vec::new();
    let mut cur: Vec<usize> = Vec::new();
    let mut cur_w = 0.0;
    for (mi, n) in naturals.iter().enumerate() {
        let w_first = n.fixed_first + n.beats.iter().sum::<f32>();
        let w = n.fixed + n.beats.iter().sum::<f32>();
        let add = if cur.is_empty() { w_first } else { w };
        if !cur.is_empty() && cur_w + add > avail {
            lines.push(std::mem::take(&mut cur));
            cur_w = 0.0;
        }
        cur_w += if cur.is_empty() { w_first } else { w };
        cur.push(mi);
        if song.headers[mi].line_break {
            lines.push(std::mem::take(&mut cur));
            cur_w = 0.0;
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }

    // Justify and place.
    let mut systems = Vec::with_capacity(lines.len());
    let mut index = vec![(0, 0); song.headers.len()];
    let line_count = lines.len();
    for (li, line) in lines.into_iter().enumerate() {
        let sy = li as f32 * system_height;
        let fixed: f32 = line.iter().enumerate().map(|(k, &mi)| if k == 0 { naturals[mi].fixed_first } else { naturals[mi].fixed }).sum();
        let stretchable: f32 = line.iter().map(|&mi| naturals[mi].beats.iter().sum::<f32>()).sum();
        let last_line = li + 1 == line_count;
        let explicit_break = line.last().map(|&mi| song.headers[mi].line_break).unwrap_or(false);
        let target = avail - fixed;
        let scale = if (last_line || explicit_break) && stretchable < target {
            // don't stretch a short last line more than 30%
            (target / stretchable).min(1.3)
        } else if stretchable > 0.0 {
            target / stretchable
        } else {
            1.0
        };
        let mut x = metrics.margin_x;
        let mut measures = Vec::with_capacity(line.len());
        for (k, &mi) in line.iter().enumerate() {
            let n = &naturals[mi];
            let head = if k == 0 { n.fixed_first } else { n.fixed };
            let content_x = x + head - MEASURE_PAD * z * 0.5;
            let mut bx = content_x;
            let mut beat_x = Vec::with_capacity(n.beats.len());
            for w in &n.beats {
                let w = w * scale;
                beat_x.push(bx + w * 0.3);
                bx += w;
            }
            let width = (bx + MEASURE_PAD * z * 0.5) - x;
            beat_x.truncate(t.measures[mi].beats.len());
            index[mi] = (li, k);
            measures.push(MeasureLayout {
                index: mi,
                x,
                width,
                content_x,
                beat_x,
                show_clef: k == 0 && opts.show_notation,
                show_key: (k == 0 && t.measures[mi].key_signature != 0) || n.show_key,
                show_time: n.show_time,
            });
            x += width;
        }
        systems.push(SystemLayout { y: sy, measures });
    }
    let height = systems.len() as f32 * system_height + 40.0 * z;
    Layout { options: opts, metrics, systems, height, index }
}

/// Result of a hit test on the score.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub measure: usize,
    pub beat: Option<usize>,
    /// Nearest string when the click was on/near the tab staff.
    pub string: Option<u8>,
}

impl Layout {
    pub fn measure(&self, index: usize) -> Option<(&SystemLayout, &MeasureLayout)> {
        let &(s, k) = self.index.get(index)?;
        let sys = self.systems.get(s)?;
        Some((sys, sys.measures.get(k)?))
    }

    /// Systems intersecting the vertical range [y0, y1].
    pub fn visible_systems(&self, y0: f32, y1: f32) -> impl Iterator<Item = (usize, &SystemLayout)> {
        let h = self.metrics.system_height;
        let first = ((y0 / h).floor().max(0.0)) as usize;
        let last = ((y1 / h).ceil().max(0.0)) as usize;
        self.systems.iter().enumerate().skip(first).take(last.saturating_sub(first) + 1)
    }

    pub fn hit_test(&self, x: f32, y: f32) -> Option<Hit> {
        let h = self.metrics.system_height;
        let si = (y / h).floor();
        if si < 0.0 {
            return None;
        }
        let sys = self.systems.get(si as usize)?;
        let m = sys.measures.iter().find(|m| x >= m.x && x < m.right())?;
        let beat = m.beat_x.iter().enumerate().min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs())).map(|(i, _)| i);
        let local_y = y - sys.y;
        let string = if self.metrics.show_tab {
            let s = ((local_y - self.metrics.tab_top) / self.metrics.tab_gap).round() as i32 + 1;
            let within =
                local_y >= self.metrics.tab_top - self.metrics.tab_gap && local_y <= self.metrics.tab_bottom() + self.metrics.tab_gap;
            if within { Some(s.clamp(1, self.metrics.strings as i32) as u8) } else { None }
        } else {
            None
        };
        Some(Hit { measure: m.index, beat, string })
    }

    /// x position for a score tick inside a measure (interpolated between
    /// beats) — used by the playback cursor so it glides smoothly.
    pub fn x_for_tick(&self, song: &Song, track: usize, measure: usize, tick: Tick) -> Option<(f32, f32)> {
        let (sys, m) = self.measure(measure)?;
        let h = &song.headers[measure];
        let beats = &song.tracks.get(track)?.measures.get(measure)?.beats;
        let mut prev = (h.start, m.content_x);
        for (i, b) in beats.iter().enumerate() {
            let bx = *m.beat_x.get(i)?;
            if b.start > tick {
                let span = (b.start - prev.0).max(1) as f32;
                let f = (tick - prev.0) as f32 / span;
                return Some((prev.1 + (bx - prev.1) * f, sys.y));
            }
            prev = (b.start, bx);
        }
        let span = (h.end() - prev.0).max(1) as f32;
        let f = ((tick - prev.0) as f32 / span).clamp(0.0, 1.0);
        Some((prev.1 + (m.right() - 6.0 * self.metrics.zoom - prev.1) * f, sys.y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(measures: usize) -> Song {
        let mut s = Song::new_default();
        for _ in 1..measures {
            s.push_measure();
        }
        s
    }

    #[test]
    fn measures_flow_into_systems_and_fill_width() {
        let s = song(40);
        let l = layout_track(&s, 0, LayoutOptions { width: 800.0, ..Default::default() });
        assert!(l.systems.len() > 1);
        let m = &l.metrics;
        for sys in &l.systems[..l.systems.len() - 1] {
            let right = sys.measures.last().unwrap().right();
            assert!((right - (800.0 - m.margin_x)).abs() < 1.0, "justified: {right}");
        }
        // every measure placed exactly once
        let count: usize = l.systems.iter().map(|s| s.measures.len()).sum();
        assert_eq!(count, 40);
    }

    #[test]
    fn hit_test_finds_measure_beat_string() {
        let s = song(4);
        let l = layout_track(&s, 0, LayoutOptions::default());
        let (sys, m) = l.measure(2).unwrap();
        let y = sys.y + l.metrics.string_y(3);
        let hit = l.hit_test(m.beat_x[0] + 1.0, y).unwrap();
        assert_eq!(hit, Hit { measure: 2, beat: Some(0), string: Some(3) });
    }

    #[test]
    fn line_break_is_respected() {
        let mut s = song(6);
        s.headers[1].line_break = true;
        let l = layout_track(&s, 0, LayoutOptions { width: 3000.0, ..Default::default() });
        assert_eq!(l.systems[0].measures.len(), 2);
    }

    #[test]
    fn visible_systems_are_a_window() {
        let s = song(200);
        let l = layout_track(&s, 0, LayoutOptions { width: 600.0, ..Default::default() });
        let h = l.metrics.system_height;
        let v: Vec<usize> = l.visible_systems(h * 3.5, h * 5.2).map(|(i, _)| i).collect();
        assert_eq!(v, vec![3, 4, 5, 6]);
    }
}
