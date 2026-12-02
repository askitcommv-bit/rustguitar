//! Score rendering (standard notation + tablature) and mouse interaction.
//!
//! Only systems that intersect the viewport are painted; the layout is
//! cached and recomputed only when the song, width, zoom or shown tracks
//! change. In multi-track mode every system stacks one staff per track.

use crate::editor::Caret;
use crate::fonts;
use crate::notation::{self, Accidental, AccidentalState};
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2, vec2};
use std::time::{Duration, Instant};
use tg_layout::{Layout, LayoutOptions, MeasureLayout, Metrics, layout_measures, layout_tracks};
use tg_model::*;

#[derive(Clone, Copy)]
pub struct Palette {
    pub paper: Color32,
    pub ink: Color32,
    pub faint: Color32,
    pub caret: Color32,
    pub play: Color32,
    pub play_bg: Color32,
    pub select: Color32,
    /// Fill behind tab numbers that are sounding right now.
    pub sounding: Color32,
    pub number: Color32,
}

impl Palette {
    /// Paper colours derived from the app theme: caret and selection in the
    /// accent, playback in the play colour.
    pub fn new(dark: bool) -> Self {
        let t = crate::ui_kit::Tokens::for_dark(dark);
        let alpha = |c: Color32, a: u8| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a);
        Palette {
            paper: t.surface,
            ink: if dark { Color32::from_rgb(222, 222, 222) } else { Color32::from_rgb(30, 30, 30) },
            faint: if dark { Color32::from_rgb(110, 110, 115) } else { Color32::from_rgb(160, 160, 160) },
            caret: t.accent,
            play: t.play,
            play_bg: alpha(t.play, if dark { 24 } else { 18 }),
            select: alpha(t.accent, if dark { 40 } else { 32 }),
            sounding: alpha(t.play, if dark { 70 } else { 48 }),
            number: t.accent,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct LayoutKey {
    revision: u64,
    /// `None` = all tracks (multi-track view).
    track: Option<usize>,
    width: i32,
    zoom: i32,
    notation: bool,
    tab: bool,
}

pub struct ScoreView {
    cache: Option<(LayoutKey, Layout)>,
    pub zoom: f32,
    pub show_notation: bool,
    pub show_tab: bool,
    pub follow: bool,
    pub music_font: bool,
    /// Stack every track's staff in each system.
    pub multi_track: bool,
    last_play_system: Option<usize>,
    last_caret: Option<Caret>,
    /// Track and last (measure, beat) of a drag selection in progress.
    drag: Option<(usize, (usize, usize))>,
    preview: Preview,
}

pub enum ScoreAction {
    /// A click on a beat; `extend` = Shift held or a drag (extend the selection).
    /// `jump`: a plain click (no drag, no Shift); while playing, playback moves there.
    SetCaret { track: usize, measure: usize, beat: usize, string: Option<u8>, extend: bool, jump: bool },
    /// Chosen from the right-click menu.
    Command(ScoreCommand),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScoreCommand {
    LoopSelection,
    Cut,
    Copy,
    Paste,
    Delete,
}

/// Everything the view needs to know about the app state for one frame.
pub struct ScoreFrame<'a> {
    pub song: &'a Song,
    pub revision: u64,
    pub caret: Caret,
    /// Selected range of the caret's track.
    pub selection: Option<Span>,
    /// Something to paste (enables Paste in the right-click menu).
    pub can_paste: bool,
    pub play: Option<(usize, Tick)>,
    pub playing: bool,
    pub dark: bool,
}

impl ScoreView {
    pub fn new(music_font: bool) -> Self {
        ScoreView {
            cache: None,
            zoom: 1.0,
            show_notation: true,
            show_tab: true,
            follow: true,
            music_font,
            multi_track: false,
            last_play_system: None,
            last_caret: None,
            drag: None,
            preview: Preview::default(),
        }
    }

    fn layout(&mut self, song: &Song, revision: u64, track: usize, width: f32) -> &Layout {
        let key = LayoutKey {
            revision,
            track: (!self.multi_track).then_some(track),
            width: width as i32,
            zoom: (self.zoom * 100.0) as i32,
            notation: self.show_notation,
            tab: self.show_tab || !self.show_notation,
        };
        if self.cache.as_ref().map(|c| c.0 != key).unwrap_or(true) {
            let opts = LayoutOptions { width, zoom: self.zoom, show_notation: key.notation, show_tab: key.tab };
            let tracks: Vec<usize> = match key.track {
                Some(t) => vec![t],
                None => (0..song.tracks.len()).collect(),
            };
            self.cache = Some((key, layout_tracks(song, &tracks, opts)));
        }
        &self.cache.as_ref().expect("just set").1
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, f: &ScoreFrame) -> Option<ScoreAction> {
        let pal = Palette::new(f.dark);
        let width = ui.available_width();
        let music_font = self.music_font;
        let follow = self.follow;
        let caret_changed = self.last_caret != Some(f.caret);
        self.last_caret = Some(f.caret);
        let layout = self.layout(f.song, f.revision, f.caret.track, width).clone();
        let mut action = None;
        let mut play_system = None;
        // vertical extent of the caret's staff (for scrolling it into view)
        let caret_range = layout.staff_of(f.caret.track).map(|s| layout.staves[s].metrics.content_range());

        egui::ScrollArea::both().auto_shrink([false, false]).show_viewport(ui, |ui, viewport| {
            let (resp, painter) = ui.allocate_painter(vec2(width, layout.height.max(viewport.height())), Sense::click_and_drag());
            let origin = resp.rect.min;
            painter.rect_filled(resp.rect, 0.0, pal.paper);
            let page = Page { painter: &painter, origin, layout: &layout, pal, song: f.song, music_font };

            for (_, sys) in layout.visible_systems(viewport.min.y, viewport.max.y) {
                page.system(sys, f);
            }

            // playback cursor, across all staves
            if let Some((measure, tick)) = f.play
                && let Some((x, sy)) = layout.x_for_tick(f.song, f.caret.track, measure, tick)
            {
                let (top, bottom) = layout.content_range();
                let p0 = origin + vec2(x, sy + top - 6.0);
                let p1 = origin + vec2(x, sy + bottom + 6.0);
                painter.line_segment([p0, p1], Stroke::new(2.0, pal.play));
                play_system = Some((sy, top, bottom));
            }

            // click: caret (Shift extends); drag: select from the press point
            // to the beat under the pointer, within the track it started in
            let hit_at = |pos: Pos2| {
                let local = pos - origin;
                layout.hit_test(local.x, local.y).and_then(|h| h.beat.map(|b| (h, b)))
            };
            let shift = ui.input(|i| i.modifiers.shift);
            if resp.drag_started_by(egui::PointerButton::Primary) {
                if let Some((hit, beat)) = ui.input(|i| i.pointer.press_origin()).and_then(hit_at) {
                    action = Some(ScoreAction::SetCaret {
                        track: hit.track,
                        measure: hit.measure,
                        beat,
                        string: hit.string,
                        extend: shift,
                        jump: false,
                    });
                    self.drag = Some((hit.track, (hit.measure, beat)));
                }
            } else if resp.dragged_by(egui::PointerButton::Primary) {
                if let (Some((track, last)), Some((hit, beat))) = (self.drag, resp.interact_pointer_pos().and_then(hit_at))
                    && hit.track == track
                    && (hit.measure, beat) != last
                {
                    action = Some(ScoreAction::SetCaret { track, measure: hit.measure, beat, string: None, extend: true, jump: false });
                    self.drag = Some((track, (hit.measure, beat)));
                }
            } else if resp.clicked()
                && let Some((hit, beat)) = resp.interact_pointer_pos().and_then(hit_at)
            {
                action = Some(ScoreAction::SetCaret {
                    track: hit.track,
                    measure: hit.measure,
                    beat,
                    string: hit.string,
                    extend: shift,
                    jump: !shift,
                });
            }
            if resp.drag_stopped() {
                self.drag = None;
            }
            resp.context_menu(|ui| {
                let selected = f.selection.is_some();
                let mut pick = |ui: &mut egui::Ui, enabled: bool, label: &str, shortcut: &str, cmd: ScoreCommand| {
                    if ui.add_enabled(enabled, egui::Button::new(label).shortcut_text(shortcut)).clicked() {
                        action = Some(ScoreAction::Command(cmd));
                        ui.close();
                    }
                };
                let loop_label = if selected { "Loop selection" } else { "Loop this measure" };
                pick(ui, true, loop_label, "Ctrl+L", ScoreCommand::LoopSelection);
                ui.separator();
                pick(ui, selected, "Cut", "Ctrl+X", ScoreCommand::Cut);
                pick(ui, selected, "Copy", "Ctrl+C", ScoreCommand::Copy);
                pick(ui, f.can_paste, "Paste", "Ctrl+V", ScoreCommand::Paste);
                pick(ui, selected, "Delete selection", "Del", ScoreCommand::Delete);
            });

            // keep the playing line (or the caret after keyboard moves) in view
            if f.playing && follow {
                if let Some((sy, top, bottom)) = play_system {
                    let si = (sy / layout.system_height) as usize;
                    if self.last_play_system != Some(si) {
                        self.last_play_system = Some(si);
                        let r = Rect::from_min_max(origin + vec2(0.0, sy + top - 30.0), origin + vec2(10.0, sy + bottom + 40.0));
                        ui.scroll_to_rect(r, Some(egui::Align::TOP));
                    }
                }
            } else {
                self.last_play_system = None;
                if caret_changed
                    && let Some((sys, m)) = layout.measure(f.caret.measure)
                    && let Some((top, bottom)) = caret_range
                {
                    let r = Rect::from_min_max(
                        origin + vec2(m.x, sys.y + top - 20.0),
                        origin + vec2(m.right().min(width), sys.y + bottom + 20.0),
                    );
                    ui.scroll_to_rect(r, None);
                }
            }
        });
        action
    }
}

/// How long the pointer must rest on a measure before its preview appears,
/// so sweeping across the grid renders nothing.
const PREVIEW_DWELL: Duration = Duration::from_millis(350);
const PREVIEW_ZOOM: f32 = 0.85;

#[derive(Clone, Copy, PartialEq)]
struct PreviewKey {
    revision: u64,
    track: usize,
    measure: usize,
    notation: bool,
    tab: bool,
}

/// Hover preview of one measure: dwell timer and the cached one-measure layout.
#[derive(Default)]
struct Preview {
    /// (track, measure) under the pointer and since when.
    target: Option<((usize, usize), Instant)>,
    cache: Option<(PreviewKey, Layout)>,
}

impl ScoreView {
    /// Hover preview of a measure of any track, drawn with the score renderer
    /// above `anchor` (the hovered cell). Call every frame with what is hovered
    /// (`None` when nothing is); it appears after a short rest and lays out
    /// only that one measure, once per (track, measure, edit).
    pub fn measure_preview(&mut self, ctx: &egui::Context, song: &Song, revision: u64, hovered: Option<(usize, usize, Rect)>, dark: bool) {
        let Some((track, measure, anchor)) = hovered.filter(|h| h.0 < song.tracks.len() && h.1 < song.headers.len()) else {
            self.preview.target = None;
            return;
        };
        let now = Instant::now();
        let since = match self.preview.target {
            Some((t, since)) if t == (track, measure) => since,
            _ => {
                self.preview.target = Some(((track, measure), now));
                now
            }
        };
        let rested = now - since;
        if rested < PREVIEW_DWELL {
            ctx.request_repaint_after(PREVIEW_DWELL - rested);
            return;
        }

        let key = PreviewKey { revision, track, measure, notation: self.show_notation, tab: self.show_tab || !self.show_notation };
        if self.preview.cache.as_ref().is_none_or(|c| c.0 != key) {
            let opts = LayoutOptions { width: 2000.0, zoom: PREVIEW_ZOOM, show_notation: key.notation, show_tab: key.tab };
            self.preview.cache = Some((key, layout_measures(song, &[track], measure..measure + 1, opts)));
        }
        let Some((_, layout)) = &self.preview.cache else { return };
        let Some((sys, ml)) = layout.measure(measure) else { return };
        let size = vec2(ml.right() + layout.margin_x, layout.system_height);
        let pal = Palette::new(dark);
        let music_font = self.music_font;
        let t = crate::ui_kit::Tokens::for_dark(dark);
        let title = format!("{} · bar {}", song.tracks[track].name, measure + 1);
        // nothing is under the caret or selected in a preview
        let caret = Caret { track: usize::MAX, ..Caret::default() };
        let frame = ScoreFrame { song, revision, caret, selection: None, can_paste: false, play: None, playing: false, dark };
        egui::Area::new(egui::Id::unique("measure_preview"))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .pivot(Align2::LEFT_BOTTOM)
            .fixed_pos(egui::pos2(anchor.min.x - 24.0, anchor.min.y - 8.0))
            .constrain(true)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                    ui.label(egui::RichText::new(title).size(11.5).color(t.text_muted));
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    let painter = ui.painter_at(rect);
                    painter.rect_filled(rect, 4.0, pal.paper);
                    let page = Page { painter: &painter, origin: rect.min - vec2(0.0, sys.y), layout, pal, song, music_font };
                    page.system(sys, &frame);
                });
            });
    }
}

/// Drawing context for the whole page (all staves).
struct Page<'a> {
    painter: &'a egui::Painter,
    origin: Pos2,
    layout: &'a Layout,
    pal: Palette,
    song: &'a Song,
    music_font: bool,
}

impl Page<'_> {
    fn system(&self, sys: &tg_layout::SystemLayout, f: &ScoreFrame) {
        let Some(first) = sys.measures.first() else { return };
        let x0 = first.x;
        let z = self.layout.zoom;
        let (top, bottom) = self.layout.content_range();

        // background for the playing measure, across all staves
        if let Some((mi, _)) = f.play
            && let Some(ml) = sys.measures.iter().find(|ml| ml.index == mi)
        {
            let r = Rect::from_min_max(self.origin + vec2(ml.x, sys.y + top - 8.0), self.origin + vec2(ml.right(), sys.y + bottom + 8.0));
            self.painter.rect_filled(r, 0.0, self.pal.play_bg);
        }

        for (si, staff) in self.layout.staves.iter().enumerate() {
            let ctx = Ctx {
                painter: self.painter,
                origin: self.origin,
                m: &staff.metrics,
                pal: self.pal,
                song: self.song,
                track: staff.track,
                staff: si,
                music_font: self.music_font,
            };
            ctx.system(sys, f, si == 0);
            if self.layout.label_width > 0.0 {
                ctx.track_label(sys.y, self.layout.margin_x, self.layout.label_width, staff.track == f.caret.track);
            }
        }

        // bracket joining the staves of a system
        if self.layout.staves.len() > 1 {
            let x = x0 - 4.0 * z;
            let p = |y: f32| self.origin + vec2(x, sys.y + y);
            self.painter.line_segment([p(top), p(bottom)], Stroke::new(2.0 * z, self.pal.ink));
        }
    }
}

/// Drawing context for one staff.
#[derive(Clone, Copy)]
struct Ctx<'a> {
    painter: &'a egui::Painter,
    origin: Pos2,
    m: &'a Metrics,
    pal: Palette,
    song: &'a Song,
    track: usize,
    /// Index of this staff in the layout.
    staff: usize,
    music_font: bool,
}

/// One drawable voice entry inside a measure.
struct Entry<'a> {
    x: f32,
    voice: &'a Voice,
    offset: Tick,
}

impl<'a> Ctx<'a> {
    fn p(&self, x: f32, y: f32) -> Pos2 {
        self.origin + vec2(x, y)
    }

    fn z(&self) -> f32 {
        self.m.zoom
    }

    fn text(&self, x: f32, y: f32, anchor: Align2, s: &str, size: f32, color: Color32) {
        self.painter.text(self.p(x, y), anchor, s, FontId::proportional(size * self.z()), color);
    }

    fn glyph(&self, x: f32, y: f32, anchor: Align2, s: &str, size: f32, color: Color32) {
        self.painter.text(self.p(x, y), anchor, s, fonts::music(size * self.z()), color);
    }

    fn line(&self, a: (f32, f32), b: (f32, f32), w: f32, c: Color32) {
        self.painter.line_segment([self.p(a.0, a.1), self.p(b.0, b.1)], Stroke::new(w, c));
    }

    /// Track name in the left gutter of a multi-track system, clipped to it.
    fn track_label(&self, y: f32, x: f32, width: f32, current: bool) {
        let (top, bottom) = self.m.content_range();
        let name = &self.song.tracks[self.track].name;
        let color = if current { self.pal.caret } else { self.pal.ink };
        let clip = Rect::from_min_max(self.p(x, y + top - 10.0), self.p(x + width - 6.0 * self.z(), y + bottom + 10.0));
        self.painter.with_clip_rect(clip).text(
            self.p(x, y + (top + bottom) / 2.0),
            Align2::LEFT_CENTER,
            name,
            FontId::proportional(10.0 * self.z()),
            color,
        );
    }

    /// Selection highlight behind one measure of this staff.
    fn selection(&self, ml: &MeasureLayout, y: f32, span: Span, measure: &Measure) {
        let z = self.z();
        let h = &self.song.headers[ml.index];
        let (x0, x1) = match span {
            Span::Measures { first, last } => {
                if !(first..=last).contains(&ml.index) {
                    return;
                }
                (ml.x, ml.right())
            }
            Span::Beats { from, to, .. } => {
                if to < h.start || from >= h.end() {
                    return;
                }
                let bx = ml.beat_x(self.staff);
                let mut selected = measure.beats.iter().zip(bx).filter(|(b, _)| (from..=to).contains(&b.start)).map(|(_, &x)| x);
                let Some(first) = selected.next() else { return };
                let last = selected.next_back().unwrap_or(first);
                let pad = 12.0 * z;
                let left = if from < h.start { ml.x } else { first - pad };
                let right = if to >= h.end() { ml.right() } else { last + pad };
                (left, right)
            }
        };
        let (top, bottom) = self.m.content_range();
        let r = Rect::from_min_max(self.p(x0, y + top - 8.0 * z), self.p(x1, y + bottom + 8.0 * z));
        self.painter.rect_filled(r, 0.0, self.pal.select);
    }

    fn system(&self, sys: &tg_layout::SystemLayout, f: &ScoreFrame, first_staff: bool) {
        let m = self.m;
        let y = sys.y;
        let Some(first) = sys.measures.first() else { return };
        let last = sys.measures.last().expect("non-empty");
        let x0 = first.x;
        let x1 = last.right();
        let ink = self.pal.ink;
        let staff = Color32::from_gray(if f.dark { 120 } else { 150 });

        if m.show_notation {
            for i in 0..5 {
                let ly = y + m.notation_top + i as f32 * m.staff_gap;
                self.line((x0, ly), (x1, ly), 1.0, staff);
            }
        }
        if m.show_tab {
            for s in 1..=m.strings as u8 {
                let ly = y + m.string_y(s);
                self.line((x0, ly), (x1, ly), 1.0, staff);
            }
            {
                // "TAB" clef
                let mid = y + (m.tab_top + m.tab_bottom()) / 2.0;
                let x = x0 + 8.0 * self.z();
                let step = m.tab_gap.min(10.0 * self.z());
                for (i, ch) in ["T", "A", "B"].iter().enumerate() {
                    self.text(x, mid + (i as f32 - 1.0) * step * 1.1, Align2::CENTER_CENTER, ch, 10.0, ink);
                }
            }
        }

        for (k, ml) in sys.measures.iter().enumerate() {
            self.measure(ml, y, k == 0, first_staff, f);
        }
        // final barline of the system
        self.barline(x1, y, ink, 1.0);
        if last.index + 1 == self.song.headers.len() {
            self.barline(x1 - 3.0 * self.z(), y, ink, 1.0);
            self.barline(x1, y, ink, 3.0);
        }
    }

    fn barline(&self, x: f32, y: f32, c: Color32, w: f32) {
        let m = self.m;
        let (top, bottom) = m.content_range();
        if m.show_notation && m.show_tab {
            self.line((x, y + m.notation_top), (x, y + m.notation_top + 4.0 * m.staff_gap), w, c);
            self.line((x, y + m.tab_top), (x, y + m.tab_bottom()), w, c);
        } else {
            self.line((x, y + top), (x, y + bottom), w, c);
        }
    }

    fn measure(&self, ml: &MeasureLayout, y: f32, first_in_system: bool, first_staff: bool, f: &ScoreFrame) {
        let m = self.m;
        let z = self.z();
        let pal = self.pal;
        let song = self.song;
        let h = &song.headers[ml.index];
        let track = &song.tracks[self.track];
        let measure = &track.measures[ml.index];
        let percussion = song.track_is_percussion(self.track);
        let beat_x = ml.beat_x(self.staff);
        let is_caret_track = self.track == f.caret.track;

        if is_caret_track && let Some(span) = f.selection {
            self.selection(ml, y, span, measure);
        }
        self.barline(ml.x, y, pal.ink, 1.0);
        if first_staff {
            self.measure_header(ml, y);
        }

        // repeats
        let top = m.content_range().0;
        if h.repeat_open {
            let x = ml.x + 2.0 * z;
            self.barline(x, y, pal.ink, 3.0);
            self.barline(x + 4.0 * z, y, pal.ink, 1.0);
            self.repeat_dots(x + 8.0 * z, y);
        }
        if h.repeat_close > 0 {
            let x = ml.right();
            self.barline(x - 1.5 * z, y, pal.ink, 3.0);
            self.barline(x - 5.0 * z, y, pal.ink, 1.0);
            self.repeat_dots(x - 9.0 * z, y);
            if h.repeat_close > 1 && first_staff {
                self.text(x - 4.0 * z, y + top - 4.0 * z, Align2::RIGHT_BOTTOM, &format!("x{}", h.repeat_close + 1), 10.0, pal.ink);
            }
        }

        // clef / key / time signature
        let mut hx = ml.x + 6.0 * z;
        if m.show_notation {
            if ml.show_clef {
                self.clef(hx, y, measure.clef);
                hx += 30.0 * z;
            }
            if ml.staves[self.staff].show_key {
                hx = self.key_signature(hx, y, measure.key_signature, measure.clef);
            }
        } else if first_in_system {
            hx += 14.0 * z;
        }
        if ml.show_time {
            let ts = h.time_signature;
            let size = if m.show_notation { 17.0 } else { 15.0 };
            let draw = |top_y: f32, bottom_y: f32| {
                self.text(hx + 8.0 * z, top_y, Align2::CENTER_CENTER, &ts.numerator.to_string(), size, pal.ink);
                self.text(hx + 8.0 * z, bottom_y, Align2::CENTER_CENTER, &(ts.denominator as u8).to_string(), size, pal.ink);
            };
            if m.show_notation {
                draw(y + m.notation_top + m.staff_gap, y + m.notation_top + 3.0 * m.staff_gap);
            }
            if m.show_tab {
                let mid = y + (m.tab_top + m.tab_bottom()) / 2.0;
                draw(mid - 8.0 * z, mid + 8.0 * z);
            }
        }

        // caret
        if is_caret_track
            && f.caret.measure == ml.index
            && let Some(&bx) = beat_x.get(f.caret.beat)
        {
            let w = 9.0 * z;
            if m.show_tab {
                let sy = y + m.string_y(f.caret.string);
                let r = Rect::from_center_size(self.p(bx, sy), vec2(w * 2.2, m.tab_gap * 1.05));
                self.painter.rect_stroke(r, 2.0, Stroke::new(1.5, pal.caret), StrokeKind::Middle);
                let (t0, _) = m.content_range();
                let col = Rect::from_min_max(self.p(bx - w * 1.2, y + t0 - 6.0 * z), self.p(bx + w * 1.2, y + m.tab_bottom() + 6.0 * z));
                self.painter.rect_stroke(col, 3.0, Stroke::new(1.0, pal.caret.gamma_multiply(0.5)), StrokeKind::Middle);
            } else {
                let col = Rect::from_min_max(
                    self.p(bx - w * 1.2, y + m.notation_top - 10.0 * z),
                    self.p(bx + w * 1.2, y + m.notation_top + 4.0 * m.staff_gap + 10.0 * z),
                );
                self.painter.rect_stroke(col, 3.0, Stroke::new(1.5, pal.caret), StrokeKind::Middle);
            }
        }

        // beats (and where playback is inside this measure, relative to its start)
        let play_at = f.play.filter(|(mi, _)| *mi == ml.index).map(|(_, tick)| tick - h.start);
        let two_voices = measure.beats.iter().any(|b| !b.voices[1].empty && !b.voices[1].notes.is_empty());
        for v in 0..MAX_VOICES {
            let entries: Vec<Entry> = measure
                .beats
                .iter()
                .enumerate()
                .filter(|(_, b)| !b.voices[v].empty)
                .filter_map(|(bi, b)| beat_x.get(bi).map(|&x| Entry { x, voice: &b.voices[v], offset: b.start - h.start }))
                .collect();
            if entries.is_empty() {
                continue;
            }
            let color = if v == 0 { pal.ink } else { Color32::from_rgb(40, 150, 90) };
            if m.show_notation {
                self.notation_voice(y, &entries, measure, track, h, v, two_voices, percussion, color);
            } else if m.show_tab && v == 0 {
                self.tab_rhythm(y, &entries, h, color);
            }
            if m.show_tab {
                self.tab_voice(y, ml, &entries, measure, v, color, play_at);
            }
        }

        // beat level decorations (text, strokes, chords)
        for (bi, b) in measure.beats.iter().enumerate() {
            let Some(&x) = beat_x.get(bi) else { continue };
            if let Some(t) = &b.text {
                self.text(x, y + m.content_range().0 - 26.0 * z, Align2::LEFT_BOTTOM, t, 10.0, pal.ink);
            }
            if let Some(c) = &b.chord
                && !c.name.is_empty()
            {
                self.text(x, y + m.content_range().0 - 14.0 * z, Align2::CENTER_BOTTOM, &c.name, 11.0, pal.ink);
            }
            if b.stroke.direction != StrokeDirection::None && m.show_tab {
                let (a, bb) = (y + m.tab_top, y + m.tab_bottom());
                let sx = x - 11.0 * z;
                self.line((sx, a), (sx, bb), 1.2, pal.ink);
                let (tip, d) = if b.stroke.direction == StrokeDirection::Up { (a, 1.0) } else { (bb, -1.0) };
                self.line((sx, tip), (sx - 3.0 * z, tip + d * 5.0 * z), 1.2, pal.ink);
                self.line((sx, tip), (sx + 3.0 * z, tip + d * 5.0 * z), 1.2, pal.ink);
            }
        }
    }

    /// Measure number, marker, tempo and alternate-ending bracket (drawn
    /// once per system, above the first staff).
    fn measure_header(&self, ml: &MeasureLayout, y: f32) {
        let m = self.m;
        let z = self.z();
        let pal = self.pal;
        let song = self.song;
        let h = &song.headers[ml.index];
        let top = m.content_range().0;
        self.text(ml.x + 2.0 * z, y + top - 12.0 * z, Align2::LEFT_BOTTOM, &(ml.index + 1).to_string(), 9.0, pal.number);

        // marker / tempo / text above
        let mut top_x = ml.x + 18.0 * z;
        if let Some(marker) = &h.marker {
            let c = Color32::from_rgb(marker.color.r, marker.color.g, marker.color.b);
            self.text(top_x, y + 4.0 * z, Align2::LEFT_TOP, &marker.title, 11.0, c);
            top_x += 10.0 * z + marker.title.len() as f32 * 6.0 * z;
        }
        let prev_tempo = ml.index.checked_sub(1).map(|i| song.headers[i].tempo);
        if prev_tempo != Some(h.tempo) {
            let bpm = h.tempo.quarter_bpm();
            let s = if (bpm - bpm.round()).abs() < 0.05 { format!("♩ = {}", bpm.round()) } else { format!("♩ = {bpm:.1}") };
            self.text(top_x, y + 4.0 * z, Align2::LEFT_TOP, &s, 11.0, pal.ink);
        }
        if h.repeat_alternative != 0 {
            let endings: Vec<String> = (0..16).filter(|b| h.repeat_alternative & (1 << b) != 0).map(|b| format!("{}.", b + 1)).collect();
            let by = y + top - 22.0 * z;
            self.line((ml.x + 2.0 * z, by), (ml.right() - 4.0 * z, by), 1.0, pal.ink);
            self.line((ml.x + 2.0 * z, by), (ml.x + 2.0 * z, by + 8.0 * z), 1.0, pal.ink);
            self.text(ml.x + 16.0 * z, by + 1.0 * z, Align2::LEFT_TOP, &endings.join(" "), 9.0, pal.ink);
        }
    }

    fn repeat_dots(&self, x: f32, y: f32) {
        let m = self.m;
        let r = 1.8 * self.z();
        if m.show_notation {
            for k in [1.5, 2.5] {
                self.painter.circle_filled(self.p(x, y + m.notation_top + k * m.staff_gap), r, self.pal.ink);
            }
        }
        if m.show_tab {
            let mid = (m.tab_top + m.tab_bottom()) / 2.0;
            for d in [-0.5, 0.5] {
                self.painter.circle_filled(self.p(x, y + mid + d * m.tab_gap * 1.5), r, self.pal.ink);
            }
        }
    }

    fn clef(&self, x: f32, y: f32, clef: Clef) {
        let m = self.m;
        let ink = self.pal.ink;
        if self.music_font {
            match clef {
                Clef::Treble => {
                    self.glyph(x + 10.0 * self.z(), y + m.notation_top + 3.0 * m.staff_gap + 1.0, Align2::CENTER_CENTER, "𝄞", 40.0, ink)
                }
                Clef::Bass => {
                    self.glyph(x + 10.0 * self.z(), y + m.notation_top + 1.4 * m.staff_gap, Align2::CENTER_CENTER, "𝄢", 30.0, ink)
                }
                Clef::Alto | Clef::Tenor => {
                    let line = if clef == Clef::Alto { 2.0 } else { 1.0 };
                    self.glyph(x + 10.0 * self.z(), y + m.notation_top + line * m.staff_gap, Align2::CENTER_CENTER, "𝄡", 30.0, ink)
                }
            }
        } else {
            let label = match clef {
                Clef::Treble => "G",
                Clef::Bass => "F",
                _ => "C",
            };
            self.text(x + 10.0 * self.z(), y + m.notation_top + 2.0 * m.staff_gap, Align2::CENTER_CENTER, label, 22.0, ink);
        }
    }

    fn key_signature(&self, mut x: f32, y: f32, key: i8, clef: Clef) -> f32 {
        let m = self.m;
        let bottom = notation::bottom_line_step(clef);
        let (order, sym, base) = if key > 0 {
            (notation::SHARP_ORDER, Accidental::Sharp, 4 * 7 + 6) // around the treble staff
        } else {
            (notation::FLAT_ORDER, Accidental::Flat, 4 * 7 + 3)
        };
        let shift = match clef {
            Clef::Bass => -14,
            Clef::Alto => -7,
            Clef::Tenor => -9,
            Clef::Treble => 0,
        };
        for &letter in order.iter().take(key.unsigned_abs() as usize) {
            // put each accidental in the octave that keeps it on the staff
            let mut step = (base + shift) / 7 * 7 + letter;
            while step > base + shift {
                step -= 7;
            }
            if step < base + shift - 5 {
                step += 7;
            }
            let sy = y + m.staff_step_y(step - bottom);
            self.accidental(x + 4.0 * self.z(), sy, sym);
            x += 8.0 * self.z();
        }
        x + 4.0 * self.z()
    }

    fn accidental(&self, x: f32, y: f32, a: Accidental) {
        let s = match a {
            Accidental::Sharp => "♯",
            Accidental::Flat => "♭",
            Accidental::Natural => "♮",
        };
        let dy = if a == Accidental::Flat { -2.0 * self.z() } else { 0.0 };
        self.glyph(x, y + dy, Align2::CENTER_CENTER, s, 15.0, self.pal.ink);
    }

    // ----- standard notation -----

    #[allow(clippy::too_many_arguments)]
    fn notation_voice(
        &self,
        y: f32,
        entries: &[Entry],
        measure: &Measure,
        track: &Track,
        h: &MeasureHeader,
        v: usize,
        two_voices: bool,
        percussion: bool,
        color: Color32,
    ) {
        let m = self.m;
        let z = self.z();
        let bottom = notation::bottom_line_step(measure.clef);
        // Guitar-family parts are written an octave above sounding pitch.
        let written_shift = if track.strings.iter().map(|s| s.value).min().unwrap_or(60) < 55 { 12 } else { 0 };
        let mut acc = AccidentalState::new(measure.key_signature);
        let rx = m.staff_gap * 0.62;
        let ry = m.staff_gap * 0.45;

        struct Head {
            x: f32,
            ys: Vec<f32>,
            value: NoteValue,
            rest: bool,
            offset: Tick,
            division: Division,
        }
        let mut heads: Vec<Head> = Vec::with_capacity(entries.len());

        for e in entries {
            let d = e.voice.duration;
            let mut ys = Vec::new();
            if !e.voice.is_rest() {
                let mut pitches: Vec<(i32, bool, u8)> = e
                    .voice
                    .notes
                    .iter()
                    .map(|n| {
                        let p = if percussion { drum_staff_pitch(n.fret) } else { track.note_pitch(n) + written_shift };
                        (p, n.tied, n.fret)
                    })
                    .collect();
                pitches.sort();
                for (pitch, tied, drum_key) in pitches {
                    let sp = notation::spell(pitch, if percussion { 0 } else { measure.key_signature });
                    let rel = sp.step - bottom;
                    let ny = y + m.staff_step_y(rel);
                    // ledger lines
                    let lx = (e.x - rx * 1.7, e.x + rx * 1.7);
                    let mut s = -2;
                    while s >= rel {
                        let ly = y + m.staff_step_y(s);
                        self.line((lx.0, ly), (lx.1, ly), 1.0, color);
                        s -= 2;
                    }
                    let mut s = 10;
                    while s <= rel {
                        let ly = y + m.staff_step_y(s);
                        self.line((lx.0, ly), (lx.1, ly), 1.0, color);
                        s += 2;
                    }
                    if !percussion
                        && !tied
                        && let Some(a) = acc.print(sp)
                    {
                        self.accidental(e.x - rx * 2.4, ny, a);
                    }
                    let hollow = matches!(d.value, NoteValue::Whole | NoteValue::Half);
                    if percussion && is_cymbal(drum_key) {
                        self.line((e.x - rx, ny - ry), (e.x + rx, ny + ry), 1.5, color);
                        self.line((e.x - rx, ny + ry), (e.x + rx, ny - ry), 1.5, color);
                    } else {
                        self.notehead(e.x, ny, rx, ry, hollow, color);
                    }
                    if d.dotted || d.double_dotted {
                        let dy = if rel % 2 == 0 { -m.staff_gap / 2.0 } else { 0.0 };
                        self.painter.circle_filled(self.p(e.x + rx * 2.0, ny + dy), 1.6 * z, color);
                        if d.double_dotted {
                            self.painter.circle_filled(self.p(e.x + rx * 2.8, ny + dy), 1.6 * z, color);
                        }
                    }
                    ys.push(ny);
                }
            } else {
                self.rest(e.x, y, d.value, color, two_voices, v);
            }
            heads.push(Head { x: e.x, ys, value: d.value, rest: e.voice.is_rest(), offset: e.offset, division: d.division });
        }

        // stems, flags, beams
        let middle = y + m.staff_step_y(4);
        let group_len = beam_group_length(h.time_signature);
        let mut i = 0;
        while i < heads.len() {
            let hd = &heads[i];
            if hd.rest || hd.value == NoteValue::Whole {
                i += 1;
                continue;
            }
            // collect a beam group
            let mut j = i + 1;
            if hd.value >= NoteValue::Eighth {
                let g = hd.offset / group_len;
                while j < heads.len()
                    && !heads[j].rest
                    && heads[j].value >= NoteValue::Eighth
                    && heads[j].offset / group_len == g
                    && heads[j].division == hd.division
                {
                    j += 1;
                }
            }
            let group = &heads[i..j];
            let up = if two_voices {
                v == 0
            } else {
                let avg: f32 =
                    group.iter().flat_map(|h| h.ys.iter()).sum::<f32>() / group.iter().map(|h| h.ys.len()).sum::<usize>().max(1) as f32;
                avg >= middle
            };
            let stem_len = 3.4 * m.staff_gap;
            let beam_y = if up {
                group.iter().flat_map(|h| h.ys.iter()).cloned().fold(f32::MAX, f32::min) - stem_len
            } else {
                group.iter().flat_map(|h| h.ys.iter()).cloned().fold(f32::MIN, f32::max) + stem_len
            };
            let stem_x = |h: &Head| if up { h.x + rx * 0.92 } else { h.x - rx * 0.92 };
            for hh in group {
                let (lo, hi) = (hh.ys.iter().cloned().fold(f32::MAX, f32::min), hh.ys.iter().cloned().fold(f32::MIN, f32::max));
                let from = if up { hi } else { lo };
                let to = if group.len() > 1 {
                    beam_y
                } else if up {
                    lo - stem_len
                } else {
                    hi + stem_len
                };
                self.line((stem_x(hh), from), (stem_x(hh), to), 1.1, color);
            }
            let thick = 3.2 * z;
            let gap = 5.0 * z * if up { 1.0 } else { -1.0 };
            if group.len() == 1 {
                let hh = &group[0];
                let flags = flag_count(hh.value);
                let lo = hh.ys.iter().cloned().fold(f32::MAX, f32::min);
                let hi = hh.ys.iter().cloned().fold(f32::MIN, f32::max);
                let tip = if up { lo - stem_len } else { hi + stem_len };
                for k in 0..flags {
                    let fy = tip + k as f32 * gap;
                    let sx = stem_x(hh);
                    let dir = if up { 1.0 } else { -1.0 };
                    let pts = vec![
                        self.p(sx, fy),
                        self.p(sx + 4.0 * z, fy + dir * 4.0 * z),
                        self.p(sx + 7.0 * z, fy + dir * 9.0 * z),
                        self.p(sx + 5.0 * z, fy + dir * 13.0 * z),
                    ];
                    self.painter.add(Shape::line(pts, Stroke::new(1.4, color)));
                }
            } else {
                let x0 = stem_x(&group[0]);
                let x1 = stem_x(group.last().expect("len>1"));
                self.beam(x0, x1, beam_y, thick, up, color);
                // secondary beams
                for level in 1..4 {
                    let by = beam_y + level as f32 * gap;
                    let mut k = 0;
                    while k < group.len() {
                        if flag_count(group[k].value) > level {
                            let mut l = k;
                            while l + 1 < group.len() && flag_count(group[l + 1].value) > level {
                                l += 1;
                            }
                            let (a, b) = if l > k {
                                (stem_x(&group[k]), stem_x(&group[l]))
                            } else if k + 1 < group.len() {
                                (stem_x(&group[k]), stem_x(&group[k]) + 7.0 * z)
                            } else {
                                (stem_x(&group[k]) - 7.0 * z, stem_x(&group[k]))
                            };
                            self.beam(a, b, by, thick, up, color);
                            k = l + 1;
                        } else {
                            k += 1;
                        }
                    }
                }
            }
            // tuplet number
            if !group[0].division.is_normal() {
                let cx = (group[0].x + group.last().expect("non-empty").x) / 2.0;
                let ty = if up { beam_y - 7.0 * z } else { beam_y + 7.0 * z };
                self.text(cx, ty, Align2::CENTER_CENTER, &group[0].division.enters.to_string(), 9.0, color);
            }
            i = j;
        }
    }

    fn beam(&self, x0: f32, x1: f32, y: f32, thick: f32, up: bool, color: Color32) {
        let (a, b) = if up { (y, y + thick) } else { (y - thick, y) };
        let r = Rect::from_min_max(self.p(x0 - 0.5, a), self.p(x1 + 0.5, b));
        self.painter.rect_filled(r, 0.0, color);
    }

    fn notehead(&self, x: f32, y: f32, rx: f32, ry: f32, hollow: bool, color: Color32) {
        let c = self.p(x, y);
        let angle: f32 = -0.35;
        let (s, co) = angle.sin_cos();
        let pts: Vec<Pos2> = (0..20)
            .map(|i| {
                let t = i as f32 / 20.0 * std::f32::consts::TAU;
                let (px, py) = (rx * t.cos(), ry * t.sin());
                c + vec2(px * co - py * s, px * s + py * co)
            })
            .collect();
        if hollow {
            self.painter.add(Shape::closed_line(pts, Stroke::new(1.6, color)));
        } else {
            self.painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
        }
    }

    fn rest(&self, x: f32, y: f32, value: NoteValue, color: Color32, two_voices: bool, v: usize) {
        let m = self.m;
        let z = self.z();
        let shift = if two_voices { if v == 0 { -1.5 } else { 1.5 } } else { 0.0 } * m.staff_gap;
        let mid = y + m.notation_top + 2.0 * m.staff_gap + shift;
        match value {
            NoteValue::Whole => {
                let r = Rect::from_min_size(self.p(x - 5.0 * z, mid - m.staff_gap), vec2(10.0 * z, m.staff_gap * 0.5));
                self.painter.rect_filled(r, 0.0, color);
            }
            NoteValue::Half => {
                let r = Rect::from_min_size(self.p(x - 5.0 * z, mid - m.staff_gap * 0.5), vec2(10.0 * z, m.staff_gap * 0.5));
                self.painter.rect_filled(r, 0.0, color);
            }
            _ if self.music_font => {
                let g = match value {
                    NoteValue::Quarter => "𝄽",
                    NoteValue::Eighth => "𝄾",
                    NoteValue::Sixteenth => "𝄿",
                    NoteValue::ThirtySecond => "𝅀",
                    _ => "𝅁",
                };
                self.glyph(x, mid, Align2::CENTER_CENTER, g, 26.0, color);
            }
            _ => {
                // simple vector fallback
                let pts = vec![
                    self.p(x - 2.0 * z, mid - 10.0 * z),
                    self.p(x + 3.0 * z, mid - 4.0 * z),
                    self.p(x - 2.0 * z, mid + 2.0 * z),
                    self.p(x + 3.0 * z, mid + 9.0 * z),
                ];
                self.painter.add(Shape::line(pts, Stroke::new(2.0, color)));
            }
        }
    }

    // ----- tablature -----

    fn tab_rhythm(&self, y: f32, entries: &[Entry], h: &MeasureHeader, color: Color32) {
        let m = self.m;
        let z = self.z();
        let top = y + m.tab_bottom() + m.tab_gap * 0.7;
        let base = y + m.rhythm_y + 12.0 * z;
        let group_len = beam_group_length(h.time_signature);
        let mut i = 0;
        while i < entries.len() {
            let e = &entries[i];
            let value = e.voice.duration.value;
            if e.voice.is_rest() || value <= NoteValue::Half {
                if value == NoteValue::Half && !e.voice.is_rest() {
                    self.line((e.x, top + 8.0 * z), (e.x, base), 1.0, color);
                }
                i += 1;
                continue;
            }
            let mut j = i + 1;
            if value >= NoteValue::Eighth {
                while j < entries.len()
                    && !entries[j].voice.is_rest()
                    && entries[j].voice.duration.value >= NoteValue::Eighth
                    && entries[j].offset / group_len == e.offset / group_len
                {
                    j += 1;
                }
            }
            for e in &entries[i..j] {
                self.line((e.x, top), (e.x, base), 1.0, color);
            }
            if j - i > 1 {
                self.beam(entries[i].x, entries[j - 1].x, base, 2.5 * z, false, color);
                for k in i..j {
                    if flag_count(entries[k].voice.duration.value) > 1 {
                        let x = entries[k].x;
                        let (a, b) = if k + 1 < j { (x, entries[k + 1].x.min(x + 8.0 * z)) } else { (x - 6.0 * z, x) };
                        self.beam(a, b, base - 4.5 * z, 2.5 * z, false, color);
                    }
                }
            } else {
                for f in 0..flag_count(value) {
                    let fy = base - f as f32 * 4.5 * z;
                    self.line((e.x, fy), (e.x + 6.0 * z, fy - 6.0 * z), 1.3, color);
                }
            }
            if e.voice.duration.dotted {
                self.painter.circle_filled(self.p(e.x + 4.0 * z, base - 2.0 * z), 1.5 * z, color);
            }
            i = j;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tab_voice(&self, y: f32, ml: &MeasureLayout, entries: &[Entry], measure: &Measure, v: usize, color: Color32, play_at: Option<Tick>) {
        let m = self.m;
        let z = self.z();
        let pal = self.pal;
        let font = 11.0;
        for (ei, e) in entries.iter().enumerate() {
            let mut labels: Vec<&str> = Vec::new();
            // sounding now: playback is between this entry's start and end
            let sounding = play_at.is_some_and(|at| e.offset <= at && at < e.offset + e.voice.duration.ticks());
            for n in &e.voice.notes {
                let sy = y + m.string_y(n.string);
                let ef = &n.effect;
                let s = if ef.dead_note {
                    "x".to_string()
                } else if n.tied || ef.ghost_note {
                    format!("({})", n.fret)
                } else if ef.harmonic.is_some() {
                    format!("<{}>", n.fret)
                } else {
                    n.fret.to_string()
                };
                let w = (s.len() as f32 * 6.2 + 3.0) * z;
                let bg = Rect::from_center_size(self.p(e.x, sy), vec2(w, m.tab_gap * 0.9));
                self.painter.rect_filled(bg, 0.0, pal.paper);
                if sounding {
                    let hi = Rect::from_center_size(self.p(e.x, sy), vec2(w + 7.0 * z, m.tab_gap * 1.15));
                    self.painter.rect_filled(hi, 4.0 * z, pal.sounding);
                    self.painter.rect_stroke(hi, 4.0 * z, Stroke::new(1.5, pal.play), StrokeKind::Inside);
                }
                let c = if sounding {
                    pal.ink
                } else if n.tied {
                    pal.faint
                } else {
                    color
                };
                self.text(e.x, sy, Align2::CENTER_CENTER, &s, font, c);
                if let Some(g) = ef.grace {
                    let gs = if g.dead { "x".to_string() } else { g.fret.to_string() };
                    self.text(e.x - 11.0 * z, sy - 1.0 * z, Align2::RIGHT_CENTER, &gs, 8.0, c);
                }
                // links to the next note on this string
                if (ef.hammer || ef.slide.is_some_and(|sl| sl.targets_next_note()))
                    && let Some(nx) = next_on_string(entries, ei, n.string)
                {
                    let (x0, x1) = (e.x + w * 0.5, nx.0 - 6.0 * z);
                    if ef.hammer {
                        let mid = (e.x + nx.0) / 2.0;
                        let pts = arc(self.p(e.x, sy - m.tab_gap * 0.45), self.p(nx.0, sy - m.tab_gap * 0.45), 5.0 * z);
                        self.painter.add(Shape::line(pts, Stroke::new(1.0, c)));
                        let label = if nx.1 >= n.fret { "H" } else { "P" };
                        self.text(mid, sy - m.tab_gap * 0.8, Align2::CENTER_BOTTOM, label, 8.0, c);
                    } else if x1 > x0 {
                        let up = nx.1 >= n.fret;
                        let d = m.tab_gap * 0.25 * if up { 1.0 } else { -1.0 };
                        self.line((x0, sy + d), (x1, sy - d), 1.1, c);
                    }
                }
                match ef.slide {
                    Some(Slide::InFromBelow) => self.line((e.x - 14.0 * z, sy + 3.0 * z), (e.x - 6.0 * z, sy - 1.0 * z), 1.1, c),
                    Some(Slide::InFromAbove) => self.line((e.x - 14.0 * z, sy - 3.0 * z), (e.x - 6.0 * z, sy + 1.0 * z), 1.1, c),
                    Some(Slide::OutDownward) => self.line((e.x + 6.0 * z, sy - 1.0 * z), (e.x + 14.0 * z, sy + 3.0 * z), 1.1, c),
                    Some(Slide::OutUpward) => self.line((e.x + 6.0 * z, sy + 1.0 * z), (e.x + 14.0 * z, sy - 3.0 * z), 1.1, c),
                    _ => {}
                }
                if let Some(b) = &ef.bend {
                    self.bend_arrow(e.x + w * 0.5, sy, y + m.effects_y, b.max_quarter_tones(), c);
                }
                if ef.palm_mute {
                    labels.push("P.M.");
                }
                if ef.let_ring {
                    labels.push("let ring");
                }
                if ef.vibrato {
                    labels.push("~~~");
                }
                if ef.tremolo_bar.is_some() {
                    labels.push("w/bar");
                }
                if ef.tapping {
                    labels.push("T");
                }
                if ef.slapping {
                    labels.push("S");
                }
                if ef.popping {
                    labels.push("P");
                }
                if ef.trill.is_some() {
                    labels.push("tr");
                }
                if ef.tremolo_picking.is_some() {
                    labels.push("≡");
                }
                if ef.fade_in {
                    labels.push("<");
                }
                if ef.accentuated {
                    labels.push(">");
                }
                if ef.heavy_accentuated {
                    labels.push("^");
                }
                if ef.staccato {
                    labels.push("·");
                }
                if matches!(ef.harmonic, Some(Harmonic { kind: HarmonicKind::Artificial, .. })) {
                    labels.push("A.H.");
                }
                if matches!(ef.harmonic, Some(Harmonic { kind: HarmonicKind::Pinch, .. })) {
                    labels.push("P.H.");
                }
            }
            labels.dedup();
            if !labels.is_empty() {
                let ly = y + m.effects_y + if v == 1 { 9.0 * z } else { 0.0 };
                self.text(e.x, ly, Align2::CENTER_CENTER, &labels.join(" "), 8.5, color);
            }
        }
        let _ = (ml, measure);
    }

    fn bend_arrow(&self, x: f32, from_y: f32, top_y: f32, quarter_tones: i8, c: Color32) {
        let z = self.z();
        let tip = self.p(x + 8.0 * z, top_y + 6.0 * z);
        let start = self.p(x, from_y);
        let ctrl = self.p(x + 8.0 * z, from_y);
        let pts: Vec<Pos2> = (0..=10)
            .map(|i| {
                let t = i as f32 / 10.0;
                let a = start.lerp(ctrl, t);
                let b = ctrl.lerp(tip, t);
                a.lerp(b, t)
            })
            .collect();
        self.painter.add(Shape::line(pts, Stroke::new(1.1, c)));
        self.painter.add(Shape::convex_polygon(vec![tip, tip + vec2(-3.0 * z, 5.0 * z), tip + vec2(3.0 * z, 5.0 * z)], c, Stroke::NONE));
        let label = match quarter_tones {
            1 => "¼".to_string(),
            2 => "½".to_string(),
            4 => "full".to_string(),
            q if q % 4 == 0 => format!("{}", q / 4),
            q => format!("{:.1}", q as f32 / 4.0),
        };
        self.text(tip.x - self.origin.x, tip.y - self.origin.y - 1.0, Align2::CENTER_BOTTOM, &label, 8.0, c);
    }
}

fn next_on_string(entries: &[Entry], i: usize, string: u8) -> Option<(f32, u8)> {
    let e = entries.get(i + 1)?;
    e.voice.note_on_string(string).map(|n| (e.x, n.fret))
}

fn arc(a: Pos2, b: Pos2, height: f32) -> Vec<Pos2> {
    (0..=12)
        .map(|i| {
            let t = i as f32 / 12.0;
            let p = a.lerp(b, t);
            p - Vec2::new(0.0, (t * std::f32::consts::PI).sin() * height)
        })
        .collect()
}

fn flag_count(v: NoteValue) -> usize {
    match v {
        NoteValue::Eighth => 1,
        NoteValue::Sixteenth => 2,
        NoteValue::ThirtySecond => 3,
        NoteValue::SixtyFourth => 4,
        _ => 0,
    }
}

/// Length of a beaming group: quarter in simple meters, dotted quarter in
/// compound meters (6/8, 9/8, 12/8).
fn beam_group_length(ts: TimeSignature) -> Tick {
    if ts.denominator == NoteValue::Eighth && ts.numerator.is_multiple_of(3) && ts.numerator > 3 {
        3 * NoteValue::Eighth.ticks()
    } else if ts.denominator >= NoteValue::Eighth {
        ts.denominator.ticks() * 2
    } else {
        QUARTER
    }
}

/// Cymbals and hi-hats are written with x noteheads.
fn is_cymbal(key: u8) -> bool {
    matches!(key, 42 | 44 | 46 | 49 | 51 | 52 | 53 | 55 | 57 | 59)
}

/// Staff position for drum notes (rough GM drum map on a treble staff).
fn drum_staff_pitch(key: u8) -> i32 {
    match key {
        35 | 36 => 65,      // bass drum: F4
        37 | 38 | 40 => 72, // snare: C5
        41 | 43 => 67,      // floor toms
        45 | 47 => 71,
        48 | 50 => 74,
        42 | 44 | 46 => 79, // hi-hat: G5
        49 | 57 | 55 | 52 => 81,
        51 | 53 | 59 => 77,
        _ => 72,
    }
}
