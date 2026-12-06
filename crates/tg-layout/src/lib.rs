//! Page layout of one or more tracks: measures flowed into systems (lines),
//! one staff per track in each system, with beat x-positions and the
//! vertical metrics of the notation and tab staves.
//!
//! All staves of a system share the measure widths, and beats that start at
//! the same tick line up across tracks: each measure is spaced on the union
//! of its tracks' beat starts. A single-track layout is the same computation
//! with one staff.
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
    /// Show lyrics under the staves of tracks that have them.
    pub show_lyrics: bool,
    /// Draw chord diagrams above the staff (tracks with chords only).
    pub chord_diagrams: bool,
    /// The whole score on one line at natural widths (horizontal scrolling);
    /// `width` and explicit line breaks are then ignored.
    pub single_line: bool,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        LayoutOptions {
            width: 1000.0,
            zoom: 1.0,
            show_notation: true,
            show_tab: true,
            show_lyrics: true,
            chord_diagrams: false,
            single_line: false,
        }
    }
}

/// Height of a chord diagram (grid, open/muted marks) at zoom 1, without its name.
pub const CHORD_DIAGRAM_H: f32 = 44.0;
/// Height of the lyrics line at zoom 1.
const LYRICS_H: f32 = 20.0;
/// Lyric font size at zoom 1 (the painter uses the same).
pub const LYRICS_SIZE: f32 = 10.5;

/// Vertical metrics of one staff (relative to the top of its system),
/// already zoomed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub zoom: f32,
    /// Distance between notation staff lines.
    pub staff_gap: f32,
    /// Distance between tab lines.
    pub tab_gap: f32,
    /// Top of this staff's band (its header lane: numbers, tempo, chords).
    pub top: f32,
    /// Bottom of this staff's band (the next staff starts here).
    pub bottom: f32,
    /// Top line of the notation staff (if shown).
    pub notation_top: f32,
    /// Top line of the tab staff (if shown).
    pub tab_top: f32,
    /// y of the effect lane above the tab (bends, P.M., let ring...).
    pub effects_y: f32,
    /// y for rhythm stems drawn under the tab when notation is hidden.
    pub rhythm_y: f32,
    /// Centre line of the lyrics (meaningful when `lyrics`).
    pub lyrics_y: f32,
    pub lyrics: bool,
    /// Height reserved for chord diagrams above the staff (0 = none).
    pub diagram_h: f32,
    /// Rows above the staff, as distances up from its top line (zoomed):
    /// bottom of the measure numbers,
    pub number_up: f32,
    /// the alternate-ending bracket line,
    pub ending_up: f32,
    /// the bottom of chord names (diagrams go above it), and with an
    /// ending bracket in the measure,
    pub chord_up: f32,
    pub chord_up_ending: f32,
    /// the bottom of beat texts (above the chord names and diagrams).
    pub text_up: f32,
    pub strings: usize,
    pub show_notation: bool,
    pub show_tab: bool,
}

impl Metrics {
    fn new(top: f32, strings: usize, opts: &LayoutOptions, z: f32, lyrics: bool, diagrams: bool) -> Metrics {
        let staff_gap = 8.0 * z;
        let tab_gap = 11.0 * z;
        let diagram_h = if diagrams { (CHORD_DIAGRAM_H + 14.0) * z } else { 0.0 };
        let mut y = top + 26.0 * z + diagram_h; // measure numbers, tempo, markers, chords
        let notation_top = y + if opts.show_notation { 24.0 * z } else { 0.0 };
        let mut lyrics_y = 0.0;
        if opts.show_notation {
            y = notation_top + 4.0 * staff_gap + 34.0 * z;
            if lyrics {
                // under the notation (stems reach about 27 below the staff)
                lyrics_y = y + 2.0 * z;
                y += LYRICS_H * z;
            }
        }
        // Tab only: the effect lane sits right above the tab, so the measure
        // numbers, ending brackets and chord names get rows of their own above it.
        let tab_only = opts.show_tab && !opts.show_notation;
        // the effect lane has two rows (line effects and one-note marks)
        let tab_top = if tab_only {
            y + 55.0 * z
        } else if opts.show_tab {
            y + 27.0 * z
        } else {
            y
        };
        let effects_y = if tab_only { tab_top - 9.0 * z } else { y + 4.0 * z };
        let (number_up, ending_up, chord_up, chord_up_ending, text_up) =
            if tab_only { (25.0, 39.0, 27.0, 42.0, 55.0) } else { (12.0, 22.0, 14.0, 25.0, 26.0) };
        if opts.show_tab {
            y = tab_top + (strings - 1) as f32 * tab_gap;
        }
        let rhythm_y = y + 10.0 * z;
        let mut bottom = y + if opts.show_notation { 26.0 * z } else { 40.0 * z };
        if lyrics && !opts.show_notation {
            // under the rhythm stems of a tab-only staff
            lyrics_y = bottom + 4.0 * z;
            bottom += LYRICS_H * z;
        }
        Metrics {
            zoom: z,
            staff_gap,
            tab_gap,
            top,
            bottom,
            notation_top,
            tab_top,
            effects_y,
            rhythm_y,
            lyrics_y,
            lyrics,
            diagram_h,
            number_up: number_up * z,
            ending_up: ending_up * z,
            chord_up: chord_up * z,
            chord_up_ending: chord_up_ending * z,
            text_up: text_up * z,
            strings,
            show_notation: opts.show_notation,
            show_tab: opts.show_tab,
        }
    }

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

    /// Top and bottom of the staff lines (for highlighting a measure).
    pub fn content_range(&self) -> (f32, f32) {
        let top = if self.show_notation { self.notation_top } else { self.tab_top };
        let bottom = if self.show_tab { self.tab_bottom() } else { self.notation_top + 4.0 * self.staff_gap };
        (top, bottom)
    }
}

/// One staff of every system: which track it shows and where.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Staff {
    pub track: usize,
    pub metrics: Metrics,
}

/// Per-staff part of a measure.
#[derive(Clone, Debug, PartialEq)]
pub struct StaffMeasure {
    /// One entry per beat of the track's measure, in beat order.
    pub beat_x: Vec<f32>,
    pub show_key: bool,
    /// Lyric syllables on this measure's beats (see [`tg_model::lyrics`]).
    pub lyrics: Vec<Syllable>,
}

/// A lyric syllable placed on a beat.
#[derive(Clone, Debug, PartialEq)]
pub struct Syllable {
    pub beat: usize,
    /// Index of the syllable in the track's lyric text (for editing).
    pub index: usize,
    pub text: String,
    /// The word continues on the next syllable.
    pub hyphen: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeasureLayout {
    pub index: usize,
    pub x: f32,
    pub width: f32,
    /// x where the first beat area starts (after clef/key/time signature).
    pub content_x: f32,
    pub show_clef: bool,
    pub show_time: bool,
    /// Indexed like [`Layout::staves`].
    pub staves: Vec<StaffMeasure>,
}

impl MeasureLayout {
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    /// Beat x-positions of one staff (empty for an unknown staff).
    pub fn beat_x(&self, staff: usize) -> &[f32] {
        self.staves.get(staff).map(|s| s.beat_x.as_slice()).unwrap_or(&[])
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
    pub staves: Vec<Staff>,
    pub zoom: f32,
    /// Left page margin; systems start at `margin_x + label_width`.
    pub margin_x: f32,
    /// Gutter for track names (multi-staff layouts only, else 0).
    pub label_width: f32,
    pub system_height: f32,
    pub systems: Vec<SystemLayout>,
    pub height: f32,
    /// Right edge of the widest system plus the margin (the scrollable
    /// width of a single-line layout).
    pub width: f32,
    /// First measure laid out (a range layout starts later than 0).
    first: usize,
    /// (measure index - first) -> (system, position in system)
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
const LABEL_W: f32 = 60.0;

/// Layout of a single track.
pub fn layout_track(song: &Song, track: usize, opts: LayoutOptions) -> Layout {
    layout_tracks(song, &[track], opts)
}

/// Layout of several tracks stacked in every system (unknown track indices
/// are skipped). Measure widths fit the busiest track and beats at the same
/// tick share one x across staves.
pub fn layout_tracks(song: &Song, tracks: &[usize], opts: LayoutOptions) -> Layout {
    layout_measures(song, tracks, 0..song.headers.len(), opts)
}

/// Layout of the measures `measures` only (e.g. one measure for a hover
/// preview): the first one shows its clef, key and time signature like the
/// start of a line. Measure indices stay the song's.
pub fn layout_measures(song: &Song, tracks: &[usize], measures: std::ops::Range<usize>, opts: LayoutOptions) -> Layout {
    let first = measures.start.min(song.headers.len());
    let end = measures.end.clamp(first, song.headers.len());
    let z = opts.zoom.clamp(0.25, 4.0);
    let tracks: Vec<usize> = tracks.iter().copied().filter(|&t| t < song.tracks.len()).collect();
    let mut staves = Vec::with_capacity(tracks.len());
    let mut top = 0.0;
    // lyric syllables per staff, grouped by measure: (measure, syllable)
    let mut lyrics: Vec<Vec<(usize, Syllable)>> = Vec::with_capacity(tracks.len());
    for &t in &tracks {
        let track = &song.tracks[t];
        let placed: Vec<(usize, Syllable)> = if opts.show_lyrics {
            tg_model::lyrics::place(track)
                .into_iter()
                .filter(|p| !p.text.is_empty())
                .map(|p| (p.measure, Syllable { beat: p.beat, index: p.index, text: p.text, hyphen: p.hyphen }))
                .collect()
        } else {
            Vec::new()
        };
        let diagrams = opts.chord_diagrams
            && track
                .measures
                .iter()
                .any(|m| m.beats.iter().any(|b| b.chord.as_ref().is_some_and(|c| c.strings.iter().any(Option::is_some))));
        let metrics = Metrics::new(top, track.strings.len().max(1), &opts, z, !placed.is_empty(), diagrams);
        lyrics.push(placed);
        top = metrics.bottom;
        staves.push(Staff { track: t, metrics });
    }
    let system_height = top;
    let margin_x = 16.0 * z;
    let label_width = if staves.len() > 1 { LABEL_W * z } else { 0.0 };
    let empty = |staves| Layout {
        options: opts,
        staves,
        zoom: z,
        margin_x,
        label_width,
        system_height,
        systems: Vec::new(),
        height: 0.0,
        width: 0.0,
        first,
        index: Vec::new(),
    };
    if staves.is_empty() {
        return empty(staves);
    }
    let avail = (opts.width - 2.0 * margin_x - label_width).max(200.0 * z);
    let left = margin_x + label_width;

    // Natural widths. `fixed` = non-stretchable header part. A measure's
    // slots are the union of its tracks' beat starts with their natural
    // widths, kept in flat arrays (`slots` indexes them) so that laying out
    // thousands of measures does not allocate per measure.
    struct Natural {
        fixed_first: f32,
        fixed: f32,
        /// Sum of the slot widths.
        stretch: f32,
        slots: std::ops::Range<usize>,
        show_time: bool,
    }
    let multi = staves.len() > 1;
    let mut naturals = Vec::with_capacity(song.headers.len());
    let mut slot_t: Vec<Tick> = Vec::with_capacity(song.headers.len() * 8);
    let mut slot_w: Vec<f32> = Vec::with_capacity(song.headers.len() * 8);
    let mut show_key: Vec<bool> = Vec::with_capacity(song.headers.len() * staves.len());
    let mut starts: Vec<(Tick, bool, f32)> = Vec::new();
    // cursor into each staff's lyrics (sorted by measure)
    let mut lyric_at: Vec<usize> = vec![0; staves.len()];
    for (mi, h) in song.headers.iter().enumerate().take(end).skip(first) {
        let prev_h = mi.checked_sub(1).filter(|_| mi > first).map(|p| &song.headers[p]);
        let show_time = prev_h.is_none_or(|p| p.time_signature != h.time_signature);
        let (mut key_change_w, mut key_first_w) = (0.0f32, 0.0f32);
        starts.clear();
        for (si, s) in staves.iter().enumerate() {
            let ms = &song.tracks[s.track].measures;
            let m = &ms[mi];
            let ly = &lyrics[si];
            while lyric_at[si] < ly.len() && ly[lyric_at[si]].0 < mi {
                lyric_at[si] += 1;
            }
            let key_w = m.key_signature.unsigned_abs() as f32 * KEY_W * z;
            let changed = mi.checked_sub(1).is_none_or(|p| ms[p].key_signature != m.key_signature) && m.key_signature != 0;
            if changed {
                key_change_w = key_change_w.max(key_w);
            }
            key_first_w = key_first_w.max(key_w);
            show_key.push(changed);
            let first_lyric = lyric_at[si];
            starts.extend(m.beats.iter().enumerate().map(|(bi, b)| {
                // a syllable needs room for itself (estimated: lyric glyphs average ~0.55 em)
                let lyric_w = ly[first_lyric..]
                    .iter()
                    .take_while(|l| l.0 == mi)
                    .find(|l| l.1.beat == bi)
                    .map_or(0.0, |l| (l.1.text.chars().count() as f32 * 0.55 * LYRICS_SIZE + if l.1.hyphen { 10.0 } else { 6.0 }) * z);
                (b.start, b.notes().any(|n| n.fret >= 10), lyric_w)
            }));
        }
        if multi {
            // one track's beats are already sorted
            starts.sort_unstable_by_key(|s| s.0);
        }
        let first = slot_t.len();
        for &(t, wide, lyric_w) in &starts {
            // the slot's minimum width so far: 22 for a two-digit fret, or a syllable's
            let min_w = if wide { 22.0 * z } else { 0.0 }.max(lyric_w);
            if slot_t.len() > first && slot_t[slot_t.len() - 1] == t {
                // same tick in another track
                let w = slot_w.last_mut().expect("parallel");
                *w = w.max(min_w);
                continue;
            }
            slot_t.push(t);
            slot_w.push(min_w);
        }
        // natural widths, at least the minimums
        for i in first..slot_t.len() {
            let next = if i + 1 < slot_t.len() { slot_t[i + 1] } else { h.end() };
            slot_w[i] = beat_space(next - slot_t[i], z).max(slot_w[i]);
        }
        if slot_t.len() == first {
            slot_t.push(h.start);
            slot_w.push(beat_space(h.length(), z));
        }
        let slots = first..slot_t.len();
        let stretch = slot_w[slots.clone()].iter().sum();
        let mut fixed = MEASURE_PAD * z + key_change_w;
        if show_time {
            fixed += TIME_W * z;
        }
        if h.repeat_open {
            fixed += 8.0 * z;
        }
        let fixed_first = MEASURE_PAD * z
            + if opts.show_notation { CLEF_W * z + key_first_w } else { 14.0 * z }
            + if show_time { TIME_W * z } else { 0.0 }
            + if h.repeat_open { 8.0 * z } else { 0.0 };
        naturals.push(Natural { fixed_first, fixed, stretch, slots, show_time });
    }

    // Greedy line breaking.
    let mut lines: Vec<Vec<usize>> = Vec::new();
    let mut cur: Vec<usize> = Vec::new();
    let mut cur_w = 0.0;
    // `lines` holds positions in the range (measure index - first)
    for (p, n) in naturals.iter().enumerate() {
        let w_first = n.fixed_first + n.stretch;
        let w = n.fixed + n.stretch;
        let add = if cur.is_empty() { w_first } else { w };
        if !cur.is_empty() && cur_w + add > avail && !opts.single_line {
            lines.push(std::mem::take(&mut cur));
            cur_w = 0.0;
        }
        cur_w += if cur.is_empty() { w_first } else { w };
        cur.push(p);
        if song.headers[first + p].line_break && !opts.single_line {
            lines.push(std::mem::take(&mut cur));
            cur_w = 0.0;
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }

    // Justify and place.
    let mut systems = Vec::with_capacity(lines.len());
    let mut index = vec![(0, 0); naturals.len()];
    let line_count = lines.len();
    let mut slot_x: Vec<f32> = Vec::new();
    for (li, line) in lines.into_iter().enumerate() {
        let sy = li as f32 * system_height;
        let fixed: f32 = line.iter().enumerate().map(|(k, &mi)| if k == 0 { naturals[mi].fixed_first } else { naturals[mi].fixed }).sum();
        let stretchable: f32 = line.iter().map(|&mi| naturals[mi].stretch).sum();
        let last_line = li + 1 == line_count;
        let explicit_break = line.last().map(|&p| song.headers[first + p].line_break).unwrap_or(false);
        let target = avail - fixed;
        let scale = if opts.single_line {
            // natural widths: nothing to fill
            1.0
        } else if (last_line || explicit_break) && stretchable < target {
            // don't stretch a short last line more than 30%
            (target / stretchable).min(1.3)
        } else if stretchable > 0.0 {
            target / stretchable
        } else {
            1.0
        };
        let mut x = left;
        let mut measures = Vec::with_capacity(line.len());
        for (k, &p) in line.iter().enumerate() {
            let mi = first + p;
            let n = &naturals[p];
            let head = if k == 0 { n.fixed_first } else { n.fixed };
            let content_x = x + head - MEASURE_PAD * z * 0.5;
            let mut bx = content_x;
            slot_x.clear();
            for &w in &slot_w[n.slots.clone()] {
                let w = w * scale;
                slot_x.push(bx + w * 0.3);
                bx += w;
            }
            let width = (bx + MEASURE_PAD * z * 0.5) - x;
            let ticks = &slot_t[n.slots.clone()];
            let staff_measures = staves
                .iter()
                .enumerate()
                .map(|(si, s)| {
                    let m = &song.tracks[s.track].measures[mi];
                    // beats and slots are both sorted by tick: walk them together
                    let mut j = 0;
                    let beat_x = m
                        .beats
                        .iter()
                        .map(|b| {
                            while j + 1 < ticks.len() && ticks[j] < b.start {
                                j += 1;
                            }
                            slot_x[j]
                        })
                        .collect();
                    let ly = &lyrics[si];
                    let from = ly.partition_point(|l| l.0 < mi);
                    let syllables = ly[from..].iter().take_while(|l| l.0 == mi).map(|l| l.1.clone()).collect();
                    StaffMeasure {
                        beat_x,
                        show_key: (k == 0 && m.key_signature != 0) || show_key[p * staves.len() + si],
                        lyrics: syllables,
                    }
                })
                .collect();
            index[p] = (li, k);
            measures.push(MeasureLayout {
                index: mi,
                x,
                width,
                content_x,
                show_clef: k == 0 && opts.show_notation,
                show_time: n.show_time,
                staves: staff_measures,
            });
            x += width;
        }
        systems.push(SystemLayout { y: sy, measures });
    }
    let height = systems.len() as f32 * system_height + 40.0 * z;
    let width = systems.iter().filter_map(|s| s.measures.last()).map(|m| m.right()).fold(0.0, f32::max) + margin_x;
    Layout { systems, height, width, index, ..empty(staves) }
}

/// Result of a hit test on the score.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    /// Staff index and the track it shows.
    pub staff: usize,
    pub track: usize,
    pub measure: usize,
    pub beat: Option<usize>,
    /// Nearest string when the click was on/near the tab staff.
    pub string: Option<u8>,
    /// Diatonic step when the click was on a notation line or space
    /// (0 = bottom line). Drum entry turns this into a kit piece.
    pub staff_step: Option<i32>,
}

impl Layout {
    pub fn measure(&self, index: usize) -> Option<(&SystemLayout, &MeasureLayout)> {
        let &(s, k) = self.index.get(index.checked_sub(self.first)?)?;
        let sys = self.systems.get(s)?;
        Some((sys, sys.measures.get(k)?))
    }

    /// Staff showing `track`, if it is in this layout.
    pub fn staff_of(&self, track: usize) -> Option<usize> {
        self.staves.iter().position(|s| s.track == track)
    }

    /// Top of the first staff's lines to the bottom of the last staff's
    /// lines, relative to the system top.
    pub fn content_range(&self) -> (f32, f32) {
        let top = self.staves.first().map(|s| s.metrics.content_range().0).unwrap_or(0.0);
        let bottom = self.staves.last().map(|s| s.metrics.content_range().1).unwrap_or(0.0);
        (top, bottom)
    }

    /// Systems intersecting the vertical range [y0, y1].
    pub fn visible_systems(&self, y0: f32, y1: f32) -> impl Iterator<Item = (usize, &SystemLayout)> {
        let h = self.system_height.max(1.0);
        let first = ((y0 / h).floor().max(0.0)) as usize;
        let last = ((y1 / h).ceil().max(0.0)) as usize;
        self.systems.iter().enumerate().skip(first).take(last.saturating_sub(first) + 1)
    }

    pub fn hit_test(&self, x: f32, y: f32) -> Option<Hit> {
        let si = (y / self.system_height.max(1.0)).floor();
        if si < 0.0 {
            return None;
        }
        let sys = self.systems.get(si as usize)?;
        let local_y = y - sys.y;
        let staff = self.staves.iter().position(|s| local_y < s.metrics.bottom).unwrap_or(self.staves.len().checked_sub(1)?);
        let m = &self.staves[staff].metrics;
        let ml = sys.measures.iter().find(|ml| x >= ml.x && x < ml.right())?;
        let beat = ml.beat_x(staff).iter().enumerate().min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs())).map(|(i, _)| i);
        let string = if m.show_tab && m.tab_gap > 0.0 {
            let s = ((local_y - m.tab_top) / m.tab_gap).round() as i32 + 1;
            let within = local_y >= m.tab_top - m.tab_gap && local_y <= m.tab_bottom() + m.tab_gap;
            if within { Some(s.clamp(1, m.strings as i32) as u8) } else { None }
        } else {
            None
        };
        let staff_step = if m.show_notation && m.staff_gap > 0.0 {
            let step = ((m.notation_top + 4.0 * m.staff_gap - local_y) / (m.staff_gap / 2.0)).round() as i32;
            let on_step = (local_y - m.staff_step_y(step)).abs() <= m.staff_gap * 0.35;
            (on_step && (-4..=16).contains(&step)).then_some(step)
        } else {
            None
        };
        Some(Hit { staff, track: self.staves[staff].track, measure: ml.index, beat, string, staff_step })
    }

    /// x position for a score tick inside a measure (interpolated between
    /// the beats of `track`) — used by the playback cursor so it glides
    /// smoothly. Returns (x, system y).
    pub fn x_for_tick(&self, song: &Song, track: usize, measure: usize, tick: Tick) -> Option<(f32, f32)> {
        let staff = self.staff_of(track)?;
        let (sys, m) = self.measure(measure)?;
        let h = &song.headers[measure];
        let beats = &song.tracks.get(track)?.measures.get(measure)?.beats;
        let beat_x = m.beat_x(staff);
        let mut prev = (h.start, m.content_x);
        for (i, b) in beats.iter().enumerate() {
            let bx = *beat_x.get(i)?;
            if b.start > tick {
                let span = (b.start - prev.0).max(1) as f32;
                let f = (tick - prev.0) as f32 / span;
                return Some((prev.1 + (bx - prev.1) * f, sys.y));
            }
            prev = (b.start, bx);
        }
        let span = (h.end() - prev.0).max(1) as f32;
        let f = ((tick - prev.0) as f32 / span).clamp(0.0, 1.0);
        Some((prev.1 + (m.right() - 6.0 * self.zoom - prev.1) * f, sys.y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_model::{Beat, Duration, Note, NoteValue, Track, fill_with_rests};

    fn song(measures: usize) -> Song {
        let mut s = Song::new_default();
        for _ in 1..measures {
            s.push_measure();
        }
        s
    }

    /// Fill a measure of `track` with equal notes of `value`.
    fn fill(s: &mut Song, track: usize, measure: usize, value: NoteValue) {
        let h = s.headers[measure].clone();
        let m = &mut s.tracks[track].measures[measure];
        m.beats.clear();
        let mut t = h.start;
        while t < h.end() {
            let mut b = Beat::rest(t, Duration::new(value));
            b.voices[0].notes.push(Note::new(1, 3));
            m.beats.push(b);
            t += value.ticks();
        }
    }

    fn with_bass(measures: usize) -> Song {
        let mut s = song(measures);
        s.tracks.push(Track::new("Bass", 1, &tg_model::tuning::BASS_4_STANDARD));
        s.update_starts();
        for mi in 0..measures {
            let h = s.headers[mi].clone();
            fill_with_rests(&mut s.tracks[1].measures[mi], h.start, h.length());
        }
        s
    }

    #[test]
    fn measures_flow_into_systems_and_fill_width() {
        let s = song(40);
        let l = layout_track(&s, 0, LayoutOptions { width: 800.0, ..Default::default() });
        assert!(l.systems.len() > 1);
        for sys in &l.systems[..l.systems.len() - 1] {
            let right = sys.measures.last().unwrap().right();
            assert!((right - (800.0 - l.margin_x)).abs() < 1.0, "justified: {right}");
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
        let y = sys.y + l.staves[0].metrics.string_y(3);
        let hit = l.hit_test(m.beat_x(0)[0] + 1.0, y).unwrap();
        assert_eq!(hit, Hit { staff: 0, track: 0, measure: 2, beat: Some(0), string: Some(3), staff_step: None });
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
        let h = l.system_height;
        let v: Vec<usize> = l.visible_systems(h * 3.5, h * 5.2).map(|(i, _)| i).collect();
        assert_eq!(v, vec![3, 4, 5, 6]);
    }

    #[test]
    fn staves_stack_with_their_own_string_counts() {
        let s = with_bass(8);
        let l = layout_tracks(&s, &[0, 1], LayoutOptions::default());
        assert_eq!(l.staves.len(), 2);
        let (a, b) = (l.staves[0].metrics, l.staves[1].metrics);
        assert_eq!((a.strings, b.strings), (6, 4));
        assert_eq!(a.top, 0.0);
        assert_eq!(b.top, a.bottom, "second staff starts where the first ends");
        assert_eq!(l.system_height, b.bottom);
        assert!(l.label_width > 0.0);
        let single = layout_track(&s, 0, LayoutOptions::default());
        assert_eq!(single.label_width, 0.0);
        assert_eq!(single.staves[0].metrics, a, "same staff geometry as a single-track layout");
        assert!(l.content_range().1 > b.tab_top);
    }

    #[test]
    fn beats_at_the_same_tick_line_up_across_tracks() {
        let mut s = with_bass(2);
        fill(&mut s, 0, 0, NoteValue::Quarter);
        fill(&mut s, 1, 0, NoteValue::Eighth);
        let l = layout_tracks(&s, &[0, 1], LayoutOptions::default());
        let (_, m) = l.measure(0).unwrap();
        let (q, e) = (m.beat_x(0), m.beat_x(1));
        assert_eq!((q.len(), e.len()), (4, 8));
        for (k, x) in q.iter().enumerate() {
            assert_eq!(*x, e[2 * k], "quarter {k} aligned with eighth {}", 2 * k);
        }
        assert!(e.windows(2).all(|w| w[1] > w[0]), "eighths strictly increasing");
        // the measure is as wide as the busier track needs
        let alone = layout_track(&s, 0, LayoutOptions::default());
        assert!(m.width > alone.measure(0).unwrap().1.width);
    }

    #[test]
    fn hit_test_picks_the_staff_under_the_pointer() {
        let s = with_bass(4);
        let l = layout_tracks(&s, &[0, 1], LayoutOptions::default());
        let (sys, m) = l.measure(1).unwrap();
        let y = sys.y + l.staves[1].metrics.string_y(2);
        let hit = l.hit_test(m.beat_x(1)[0], y).unwrap();
        assert_eq!((hit.staff, hit.track, hit.measure, hit.string), (1, 1, 1, Some(2)));
        let y0 = sys.y + l.staves[0].metrics.string_y(5);
        assert_eq!(l.hit_test(m.beat_x(0)[0], y0).unwrap().track, 0);
    }

    #[test]
    fn single_track_layout_equals_one_staff_multi_layout() {
        let mut s = with_bass(12);
        fill(&mut s, 0, 3, NoteValue::Sixteenth);
        let opts = LayoutOptions { width: 700.0, ..Default::default() };
        assert_eq!(layout_track(&s, 1, opts), layout_tracks(&s, &[1], opts));
        assert!(layout_tracks(&s, &[9], opts).systems.is_empty(), "unknown tracks are skipped");
    }

    #[test]
    fn a_single_measure_lays_out_like_the_start_of_a_line() {
        let mut s = song(10);
        fill(&mut s, 0, 6, NoteValue::Eighth);
        let opts = LayoutOptions { width: 2000.0, ..Default::default() };
        let l = layout_measures(&s, &[0], 6..7, opts);
        assert_eq!(l.systems.len(), 1);
        assert_eq!(l.systems[0].measures.len(), 1);
        let (_, m) = l.measure(6).expect("measure 6 keeps its song index");
        assert_eq!(m.index, 6);
        assert!(m.show_clef && m.show_time, "clef and time signature like the first measure of a line");
        assert_eq!(m.beat_x(0).len(), 8);
        assert!(l.measure(5).is_none() && l.measure(7).is_none(), "nothing else laid out");
        // the same beats as in the full layout, just positioned on their own
        let full = layout_track(&s, 0, opts);
        assert_eq!(full.measure(6).unwrap().1.beat_x(0).len(), 8);
        // hit testing reports the song's measure index
        let y = l.systems[0].y + l.staves[0].metrics.string_y(1);
        assert_eq!(l.hit_test(m.beat_x(0)[3], y).map(|h| (h.measure, h.beat)), Some((6, Some(3))));
        // out-of-range requests are empty, not a panic
        assert!(layout_measures(&s, &[0], 40..50, opts).systems.is_empty());
    }

    #[test]
    fn single_line_keeps_every_measure_on_one_system() {
        let mut s = song(300);
        s.headers[10].line_break = true;
        let opts = LayoutOptions { width: 800.0, single_line: true, ..Default::default() };
        let l = layout_track(&s, 0, opts);
        assert_eq!(l.systems.len(), 1);
        assert_eq!(l.systems[0].measures.len(), 300);
        assert!(l.width > 800.0 * 10.0, "much wider than the window: {}", l.width);
        // natural widths: the window width changes nothing
        assert_eq!(l.systems, layout_track(&s, 0, LayoutOptions { width: 1600.0, ..opts }).systems);
        // hit testing and the play cursor work far along the line
        let (sys, m) = l.measure(250).unwrap();
        let y = sys.y + l.staves[0].metrics.string_y(2);
        assert_eq!(l.hit_test(m.beat_x(0)[0], y).map(|h| h.measure), Some(250));
        assert!(l.x_for_tick(&s, 0, 250, s.headers[250].start).is_some());
    }

    #[test]
    fn lyrics_get_a_line_and_room() {
        let mut s = song(4);
        fill(&mut s, 0, 0, NoteValue::Sixteenth);
        let plain = layout_track(&s, 0, LayoutOptions::default());
        s.tracks[0].lyrics = tg_model::Lyrics { from: 1, text: "su-per-ca-li-fra-gi-lis-tic ex-pi-a-li-do-cious".into() };
        let with = layout_track(&s, 0, LayoutOptions::default());
        let m = with.staves[0].metrics;
        assert!(m.lyrics && m.lyrics_y > m.notation_top, "a lyrics line under the notation");
        assert!(with.system_height > plain.system_height);
        let (_, ml) = with.measure(0).unwrap();
        assert_eq!(ml.staves[0].lyrics.len(), 14);
        assert!(ml.staves[0].lyrics[0].hyphen);
        // sixteenths spread out to fit their syllables
        assert!(ml.width > plain.measure(0).unwrap().1.width);
        // hidden lyrics take no room
        let hidden = layout_track(&s, 0, LayoutOptions { show_lyrics: false, ..Default::default() });
        assert_eq!(hidden.system_height, plain.system_height);
    }
}
