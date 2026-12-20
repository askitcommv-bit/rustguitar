//! Score rendering (standard notation + tablature) and mouse interaction.
//!
//! Only systems that intersect the viewport are painted; the layout is
//! cached and recomputed only when the song, width, zoom or shown tracks
//! change. In multi-track mode every system stacks one staff per track.

use crate::editor::Caret;
use crate::egui_canvas::{EguiCanvas, from_color32};
use crate::pitch;
use egui::{Align2, Color32, Pos2, Rect, Sense, Stroke, vec2};
use std::time::{Duration, Instant};
use tg_layout::{Layout, LayoutOptions, layout_measures, layout_tracks};
use tg_model::drums;
use tg_model::*;
use tg_render::{CaretMark, Marks, ScorePainter, Style};

/// The score palette for the app theme: caret and selection in the accent,
/// playback in the play colour.
pub fn palette(dark: bool) -> tg_render::Palette {
    let t = crate::ui_kit::Tokens::for_dark(dark);
    let alpha = |c: Color32, a: u8| from_color32(c).with_alpha(a);
    tg_render::Palette {
        paper: from_color32(t.surface),
        ink: if dark { tg_render::Color::gray(222) } else { tg_render::Color::gray(30) },
        faint: if dark { tg_render::Color::rgb(110, 110, 115) } else { tg_render::Color::gray(160) },
        staff: tg_render::Color::gray(if dark { 120 } else { 150 }),
        voice2: tg_render::Color::rgb(40, 150, 90),
        caret: from_color32(t.accent),
        play: from_color32(t.play),
        play_bg: alpha(t.play, if dark { 24 } else { 18 }),
        select: alpha(t.accent, if dark { 40 } else { 32 }),
        // Medium cyan: pale cyan disappears on white paper. Brighter on the dark page.
        moving: if dark { tg_render::Color::rgb(72, 220, 232) } else { tg_render::Color::rgb(0, 148, 176) },
        sounding: alpha(t.play, if dark { 70 } else { 48 }),
        number: from_color32(t.accent),
        lyrics: if dark { tg_render::Color::gray(222) } else { tg_render::Color::gray(30) },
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
    lyrics: bool,
    diagrams: bool,
    single_line: bool,
    /// Tracks left out of the all-tracks view (as a hash).
    hidden: u64,
}

/// How the horizontal view follows playback.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum HorizontalFollow {
    /// The cursor runs across the view, which jumps ahead near the right edge.
    #[default]
    Page,
    /// The cursor stops in the middle and the score scrolls under it.
    Center,
    /// The cursor stops near the left edge and the score scrolls under it.
    Left,
}

impl HorizontalFollow {
    pub const ALL: [HorizontalFollow; 3] = [HorizontalFollow::Page, HorizontalFollow::Center, HorizontalFollow::Left];

    pub fn label(self) -> &'static str {
        match self {
            HorizontalFollow::Page => "Turn pages",
            HorizontalFollow::Center => "Cursor in the centre, score scrolls",
            HorizontalFollow::Left => "Cursor on the left, score scrolls",
        }
    }

    /// Where a scrolling cursor stays, as a fraction of the view width.
    fn anchor(self) -> Option<f32> {
        match self {
            HorizontalFollow::Page => None,
            HorizontalFollow::Center => Some(0.5),
            HorizontalFollow::Left => Some(0.22),
        }
    }
}

pub struct ScoreView {
    cache: Option<(LayoutKey, Layout)>,
    pub zoom: f32,
    pub show_notation: bool,
    pub show_tab: bool,
    pub show_lyrics: bool,
    pub chord_diagrams: bool,
    /// The whole score on one line, scrolling sideways.
    pub horizontal: bool,
    pub horizontal_follow: HorizontalFollow,
    pub follow: bool,
    pub music_font: bool,
    /// Stack every track's staff in each system.
    pub multi_track: bool,
    /// Tracks left out of the all-tracks view (right-click a track).
    pub hidden: Vec<usize>,
    last_play_system: Option<usize>,
    last_caret: Option<Caret>,
    /// A drag in progress: selecting beats, or moving notes on the staff.
    drag: Option<Drag>,
    preview: Preview,
    /// Screen position of the layout's origin in the last frame.
    last_origin: Option<Pos2>,
    /// Bring the caret (where playback starts) into view next frame.
    reveal: bool,
}

enum Drag {
    /// Selecting beats. Last beat the pointer was on.
    Select { track: usize, last: (usize, usize) },
    /// Moving notes. Last staff step reported to the app.
    Pitch { last_step: i32 },
}

pub enum ScoreAction {
    /// A click on a beat; `extend` = Shift held or a drag (extend the selection).
    /// `jump`: a plain click (no drag, no Shift); while playing, playback moves there.
    /// `drum` is the kit piece of a plain click on an empty drum staff position.
    /// `focus_note` is a click on one notehead (or a tab number that has a note).
    /// `voice` switches the caret's voice when the click landed in the other one.
    SetCaret {
        track: usize,
        measure: usize,
        beat: usize,
        string: Option<u8>,
        extend: bool,
        jump: bool,
        drum: Option<u8>,
        voice: Option<usize>,
        focus_note: bool,
    },
    /// Click on an empty pitched staff: enter a note on this line or space.
    EnterStaff { track: usize, measure: usize, beat: usize, step: i32 },
    /// Press on the notation of a beat that has notes. `string` is the
    /// notehead under the pointer; without it the beat's notes move together.
    /// `selection` moves the current selection instead.
    PitchGrab { track: usize, measure: usize, beat: usize, voice: usize, string: Option<u8>, step: i32, selection: bool },
    /// The pointer moved to another staff step during a pitch drag.
    PitchMove { step: i32 },
    /// The pitch drag ended. `step` is set when that last position was not reported yet.
    PitchDrop { step: Option<i32> },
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
    /// Notes a pitch edit will move, drawn in cyan.
    pub moving: &'a [tg_render::MovingNote],
}

impl ScoreFrame<'_> {
    fn marks(&self) -> Marks<'_> {
        let c = self.caret;
        Marks {
            caret: Some(CaretMark { track: c.track, measure: c.measure, beat: c.beat, string: c.string }),
            selection: self.selection,
            play: self.play,
            current_track: Some(c.track),
            moving: self.moving,
        }
    }
}

impl ScoreView {
    pub fn new(music_font: bool) -> Self {
        ScoreView {
            cache: None,
            zoom: 1.0,
            show_notation: true,
            show_tab: true,
            show_lyrics: true,
            chord_diagrams: false,
            horizontal: false,
            horizontal_follow: HorizontalFollow::Page,
            follow: true,
            music_font,
            multi_track: false,
            hidden: Vec::new(),
            last_play_system: None,
            last_caret: None,
            drag: None,
            preview: Preview::default(),
            last_origin: None,
            reveal: false,
        }
    }

    fn layout(&mut self, song: &Song, revision: u64, track: usize, width: f32) -> &Layout {
        let key = LayoutKey {
            revision,
            track: (!self.multi_track).then_some(track),
            // one line ignores the window width: resizing needs no new layout
            width: if self.horizontal { 0 } else { width as i32 },
            zoom: (self.zoom * 100.0) as i32,
            notation: self.show_notation,
            tab: self.show_tab || !self.show_notation,
            lyrics: self.show_lyrics,
            diagrams: self.chord_diagrams,
            single_line: self.horizontal,
            hidden: self.hidden.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &t| (h ^ (t as u64 + 1)).wrapping_mul(0x0100_0000_01b3)),
        };
        if self.cache.as_ref().map(|c| c.0 != key).unwrap_or(true) {
            let opts = LayoutOptions {
                width,
                zoom: self.zoom,
                show_notation: key.notation,
                show_tab: key.tab,
                show_lyrics: key.lyrics,
                chord_diagrams: key.diagrams,
                single_line: key.single_line,
            };
            let tracks: Vec<usize> = match key.track {
                Some(t) => vec![t],
                None => {
                    let shown: Vec<usize> = (0..song.tracks.len()).filter(|t| !self.hidden.contains(t)).collect();
                    // hiding everything would show nothing: show the current track
                    if shown.is_empty() { vec![track] } else { shown }
                }
            };
            self.cache = Some((key, layout_tracks(song, &tracks, opts)));
        }
        &self.cache.as_ref().expect("just set").1
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, f: &ScoreFrame) -> Option<ScoreAction> {
        let style = Style { palette: palette(f.dark), music_font: self.music_font };
        let width = ui.available_width();
        let follow = self.follow;
        // Stop asks to scroll back to the caret, where playback started. The
        // player only reports stopped a frame later, and this frame is still
        // following the playhead, so hold the request until it has landed.
        let mut reveal = std::mem::take(&mut self.reveal);
        if reveal && f.playing {
            self.reveal = true;
            reveal = false;
            ui.ctx().request_repaint();
        }
        let caret_changed = self.last_caret != Some(f.caret) || reveal;
        self.last_caret = Some(f.caret);
        let layout = self.layout(f.song, f.revision, f.caret.track, width).clone();
        let mut action = None;
        let mut play_system = None;
        // vertical extent of the caret's staff (for scrolling it into view)
        let caret_range = layout.staff_of(f.caret.track).map(|s| layout.staves[s].metrics.content_range());
        // the playback cursor follows the caret's track, or the first one shown when it is hidden
        let cursor_track =
            if layout.staff_of(f.caret.track).is_some() { f.caret.track } else { layout.staves.first().map_or(f.caret.track, |s| s.track) };

        let horizontal = self.horizontal;
        // On one line the wheel scrolls sideways (unless the stacked tracks
        // are taller than the view, where it keeps scrolling down; Shift+wheel
        // always goes sideways).
        if horizontal && layout.height <= ui.available_height() && ui.rect_contains_pointer(ui.max_rect()) {
            ui.input_mut(|i| {
                if i.smooth_scroll_delta.x == 0.0 {
                    i.smooth_scroll_delta = vec2(i.smooth_scroll_delta.y, 0.0);
                }
            });
        }
        let content_w = if horizontal { layout.width.max(width) } else { width };
        let mut scroll = egui::ScrollArea::both().auto_shrink([false, false]);
        // Continuous follow: the cursor glides to its anchor, then stays there
        // while the score moves under it (set every frame, so it is smooth).
        let anchor = self.horizontal_follow.anchor().filter(|_| horizontal && follow && f.playing);
        if let Some(frac) = anchor
            && let Some((x, _)) = f.play.and_then(|(m, t)| layout.x_for_tick(f.song, cursor_track, m, t))
        {
            let max = (content_w - width).max(0.0);
            scroll = scroll.horizontal_scroll_offset((x - width * frac).clamp(0.0, max));
        }
        let continuous = anchor.is_some();
        scroll.show_viewport(ui, |ui, viewport| {
            let (resp, painter) = ui.allocate_painter(vec2(content_w, layout.height.max(viewport.height())), Sense::click_and_drag());
            let origin = resp.rect.min;
            self.last_origin = Some(origin);
            painter.rect_filled(resp.rect, 0.0, crate::egui_canvas::color(style.palette.paper));
            let canvas = EguiCanvas::new(&painter);
            let page = ScorePainter { canvas: &canvas, layout: &layout, song: f.song, style, origin: tg_render::pt(origin.x, origin.y) };
            let marks = f.marks();
            let visible = horizontal.then_some((viewport.min.x - 40.0, viewport.max.x + 40.0));
            for (_, sys) in layout.visible_systems(viewport.min.y, viewport.max.y) {
                page.system_in(sys, &marks, visible);
                if horizontal && viewport.min.x > layout.margin_x {
                    page.sticky_labels(sys, viewport.min.x, &marks);
                }
            }

            // playback cursor, across all staves
            if let Some((measure, tick)) = f.play
                && let Some((x, sy)) = layout.x_for_tick(f.song, cursor_track, measure, tick)
            {
                let (top, bottom) = layout.content_range();
                let p0 = origin + vec2(x, sy + top - 6.0);
                let p1 = origin + vec2(x, sy + bottom + 6.0);
                painter.line_segment([p0, p1], Stroke::new(2.0, crate::egui_canvas::color(style.palette.play)));
                play_system = Some((sy, top, bottom));
            }

            // On the notation staff a drag moves pitches and a click on an
            // empty beat enters a note. Tab, Shift, and an empty staff still
            // drag out a beat selection.
            let hit_at = |pos: Pos2| {
                let local = pos - origin;
                layout.hit_test(local.x, local.y).and_then(|h| h.beat.map(|b| (h, b)))
            };
            let step_at = |pos: Pos2, hit: tg_layout::Hit| notation_step(&layout, origin, pos, hit);
            let shift = ui.input(|i| i.modifiers.shift);
            let pointer = resp.interact_pointer_pos();
            if resp.drag_stopped() {
                if let Some(Drag::Pitch { last_step }) = self.drag {
                    let step = pointer.and_then(|pos| hit_at(pos).and_then(|(hit, _)| step_at(pos, hit))).filter(|step| *step != last_step);
                    action = Some(ScoreAction::PitchDrop { step });
                }
                self.drag = None;
            } else if resp.drag_started_by(egui::PointerButton::Primary) {
                if let Some(pos) = ui.input(|i| i.pointer.press_origin())
                    && let Some((hit, beat)) = hit_at(pos)
                {
                    let step = step_at(pos, hit).filter(|_| !shift);
                    let in_selection = step.is_some()
                        && hit.track == f.caret.track
                        && f.selection.is_some_and(|span| {
                            pitch::selection_moves_together(span) && pitch::span_contains(f.song, hit.track, hit.measure, beat, span)
                        });
                    if let Some(step) = step
                        && (in_selection || pitch::beat_has_notes(f.song, hit.track, hit.measure, beat))
                    {
                        let (voice, string) = if in_selection {
                            (f.caret.voice, None)
                        } else {
                            match pitch::note_on_step(f.song, hit.track, hit.measure, beat, step, f.caret.voice) {
                                Some((voice, string)) => (voice, Some(string)),
                                None => (
                                    pitch::voice_with_notes(f.song, hit.track, hit.measure, beat, f.caret.voice).unwrap_or(f.caret.voice),
                                    None,
                                ),
                            }
                        };
                        action = Some(ScoreAction::PitchGrab {
                            track: hit.track,
                            measure: hit.measure,
                            beat,
                            voice,
                            string,
                            step,
                            selection: in_selection,
                        });
                        self.drag = Some(Drag::Pitch { last_step: step });
                    } else {
                        action = Some(ScoreAction::SetCaret {
                            track: hit.track,
                            measure: hit.measure,
                            beat,
                            string: hit.string,
                            extend: shift,
                            jump: false,
                            drum: None,
                            voice: None,
                            focus_note: false,
                        });
                        self.drag = Some(Drag::Select { track: hit.track, last: (hit.measure, beat) });
                    }
                }
            } else if resp.dragged_by(egui::PointerButton::Primary) {
                match self.drag {
                    Some(Drag::Select { track, last }) => {
                        if let Some((hit, beat)) = pointer.and_then(hit_at)
                            && hit.track == track
                            && (hit.measure, beat) != last
                        {
                            action = Some(ScoreAction::SetCaret {
                                track,
                                measure: hit.measure,
                                beat,
                                string: None,
                                extend: true,
                                jump: false,
                                drum: None,
                                voice: None,
                                focus_note: false,
                            });
                            self.drag = Some(Drag::Select { track, last: (hit.measure, beat) });
                        }
                    }
                    Some(Drag::Pitch { last_step }) => {
                        if let Some(step) = pointer.and_then(|pos| hit_at(pos).and_then(|(hit, _)| step_at(pos, hit)))
                            && step != last_step
                        {
                            action = Some(ScoreAction::PitchMove { step });
                            self.drag = Some(Drag::Pitch { last_step: step });
                        }
                    }
                    None => {}
                }
            } else if resp.clicked()
                && let Some(pos) = pointer
                && let Some((hit, beat)) = hit_at(pos)
            {
                action = Some(click_action(f, hit, beat, shift, step_at(pos, hit)));
            }
            resp.context_menu(|ui| {
                let selected = f.selection.is_some();
                let mut pick = |ui: &mut egui::Ui, enabled: bool, label: &str, shortcut: &str, cmd: ScoreCommand| {
                    let sc = crate::app::shortcut_label(shortcut);
                    if ui.add_enabled(enabled, egui::Button::new(label).shortcut_text(sc.as_ref())).clicked() {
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
            if continuous {
                // the scroll offset already follows the cursor
            } else if f.playing && follow && horizontal {
                // keep the cursor in the left part of the view, turning the page early
                if let Some((x, _)) = f.play.and_then(|(m, t)| layout.x_for_tick(f.song, cursor_track, m, t)) {
                    let vw = viewport.width();
                    if x < viewport.min.x + vw * 0.1 || x > viewport.max.x - vw * 0.25 {
                        let left = x - vw * 0.2;
                        let r = Rect::from_min_max(origin + vec2(left, viewport.min.y), origin + vec2(left + 1.0, viewport.min.y + 1.0));
                        ui.scroll_to_rect(r, Some(egui::Align::Min));
                    }
                }
            } else if f.playing && follow {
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
                    if reveal && horizontal {
                        // back where playback starts, placed as the follow mode places the cursor
                        let x = m.beat_x(layout.staff_of(f.caret.track).unwrap_or(0)).get(f.caret.beat).copied().unwrap_or(m.x);
                        let left = x - viewport.width() * self.horizontal_follow.anchor().unwrap_or(0.1);
                        let r =
                            Rect::from_min_max(origin + vec2(left, sys.y + top - 20.0), origin + vec2(left + 1.0, sys.y + bottom + 20.0));
                        ui.scroll_to_rect(r, Some(egui::Align::Min));
                    } else {
                        let r = Rect::from_min_max(
                            origin + vec2(m.x, sys.y + top - 20.0),
                            origin + vec2(if horizontal { m.right() } else { m.right().min(width) }, sys.y + bottom + 20.0),
                        );
                        ui.scroll_to_rect(r, if reveal { Some(egui::Align::Center) } else { None });
                    }
                }
            }
        });
        action
    }
}

impl ScoreView {
    /// After Stop: scroll back to the caret, where the next Play starts.
    pub fn reveal_caret(&mut self) {
        self.reveal = true;
    }

    /// Where the lyric line under a beat was on screen in the last frame
    /// (centre point) and the score's zoom, for the in-score lyric editor.
    /// Without lyrics yet, a line just under the staff.
    pub fn lyric_anchor(&self, track: usize, measure: usize, beat: usize) -> Option<(Pos2, f32)> {
        let (_, layout) = self.cache.as_ref()?;
        let origin = self.last_origin?;
        let staff = layout.staff_of(track)?;
        let (sys, ml) = layout.measure(measure)?;
        let x = *ml.beat_x(staff).get(beat)?;
        let m = &layout.staves[staff].metrics;
        let z = layout.zoom;
        let y = if m.lyrics {
            m.lyrics_y + 8.0 * z
        } else if m.show_notation {
            m.notation_top + 4.0 * m.staff_gap + 42.0 * z
        } else {
            m.content_range().1 + 34.0 * z
        };
        Some((origin + vec2(x, sys.y + y), z))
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
    lyrics: bool,
    diagrams: bool,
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

        let key = PreviewKey {
            revision,
            track,
            measure,
            notation: self.show_notation,
            tab: self.show_tab || !self.show_notation,
            lyrics: self.show_lyrics,
            diagrams: self.chord_diagrams,
        };
        if self.preview.cache.as_ref().is_none_or(|c| c.0 != key) {
            let opts = LayoutOptions {
                width: 2000.0,
                zoom: PREVIEW_ZOOM,
                show_notation: key.notation,
                show_tab: key.tab,
                show_lyrics: key.lyrics,
                chord_diagrams: key.diagrams,
                single_line: false,
            };
            self.preview.cache = Some((key, layout_measures(song, &[track], measure..measure + 1, opts)));
        }
        let Some((_, layout)) = &self.preview.cache else { return };
        let Some((sys, ml)) = layout.measure(measure) else { return };
        let size = vec2(ml.right() + layout.margin_x, layout.system_height);
        let style = Style { palette: palette(dark), music_font: self.music_font };
        let t = crate::ui_kit::Tokens::for_dark(dark);
        let title = format!("{} · bar {}", song.tracks[track].name, measure + 1);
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
                    painter.rect_filled(rect, 4.0, crate::egui_canvas::color(style.palette.paper));
                    let canvas = EguiCanvas::new(&painter);
                    let origin = tg_render::pt(rect.min.x, rect.min.y - sys.y);
                    // nothing is under the caret or selected in a preview
                    ScorePainter { canvas: &canvas, layout, song, style, origin }.system(sys, &Marks::default());
                });
            });
    }
}

/// Staff step when the pointer is on the notation, not the tab.
/// A y that is closer to a string than to a staff step belongs to the tab.
fn notation_step(layout: &Layout, origin: Pos2, pos: Pos2, hit: tg_layout::Hit) -> Option<i32> {
    let step = hit.staff_step?;
    let local = pos - origin;
    let si = (local.y / layout.system_height.max(1.0)).floor();
    if si < 0.0 {
        return Some(step);
    }
    let sys = layout.systems.get(si as usize)?;
    let local_y = local.y - sys.y;
    let m = &layout.staves.get(hit.staff)?.metrics;
    if let Some(string) = hit.string {
        let d_staff = (local_y - m.staff_step_y(step)).abs();
        let d_tab = (local_y - m.string_y(string)).abs();
        if d_tab <= d_staff {
            return None;
        }
    }
    Some(step)
}

fn click_action(f: &ScoreFrame, hit: tg_layout::Hit, beat: usize, shift: bool, step: Option<i32>) -> ScoreAction {
    let caret = |string, extend, jump, drum, voice, focus_note| ScoreAction::SetCaret {
        track: hit.track,
        measure: hit.measure,
        beat,
        string,
        extend,
        jump,
        drum,
        voice,
        focus_note,
    };
    let Some(step) = step.filter(|_| !shift) else {
        let focus = !shift && hit.string.is_some_and(|s| pitch::string_has_note(f.song, hit.track, hit.measure, beat, f.caret.voice, s));
        return caret(hit.string, shift, !shift, None, None, focus);
    };
    if let Some((voice, string)) = pitch::note_on_step(f.song, hit.track, hit.measure, beat, step, f.caret.voice) {
        return caret(Some(string), false, true, None, Some(voice), true);
    }
    if !f.song.track_is_percussion(hit.track) && !pitch::beat_has_notes(f.song, hit.track, hit.measure, beat) {
        return ScoreAction::EnterStaff { track: hit.track, measure: hit.measure, beat, step };
    }
    if f.song.track_is_percussion(hit.track) {
        let drum = drums::key_at(drums::pitch_on_step(step));
        return caret(None, false, true, drum, None, false);
    }
    let voice = pitch::voice_with_notes(f.song, hit.track, hit.measure, beat, f.caret.voice);
    caret(None, false, true, None, voice, false)
}
