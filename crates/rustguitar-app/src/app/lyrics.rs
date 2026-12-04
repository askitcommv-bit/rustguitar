//! Lyrics editing, two ways over the same text (`tg_model::lyrics`):
//!
//! * the Lyrics panel (Shift+Y): type or paste a track's whole lyrics and
//!   choose the start bar; syllables flow onto the notes as you type;
//! * typing in the score (Y): a small field on the lyric line under the
//!   caret's note. Space or `-` moves to the next note (`-` keeps the word
//!   together with a hyphen), Tab / Shift+Tab move forward / back,
//!   Backspace in an empty field goes back, Enter or Esc stops.
//!
//! The score always shows the text as it is, so both stay in step.

use super::App;
use crate::ui_kit::Tokens;
use egui::{Key, RichText};
use tg_model::lyrics;
use tg_model::{Song, Track};

/// The in-score lyric field.
pub(super) struct LyricTyping {
    track: usize,
    buffer: String,
    hyphen: bool,
    /// The field should take keyboard focus (first frame, after moving).
    focus: bool,
}

/// The Lyrics panel.
#[derive(Default)]
pub(super) struct LyricsPanel {
    pub open: bool,
    /// The song before the edits in progress (one undo step per edit session).
    before: Option<Song>,
}

impl App {
    // ---------------------------------------------------------- typing in the score

    /// Start typing lyrics at the caret (or the next note that can take a
    /// syllable).
    pub(super) fn start_lyric_typing(&mut self) {
        self.finish_lyrics_panel_edit();
        let c = self.editor.caret;
        let Some(track) = self.doc.song.tracks.get(c.track) else { return };
        if self.doc.song.track_is_percussion(c.track) {
            self.notes.info("Lyrics go on pitched tracks, not drums");
            return;
        }
        let Some((m, b)) = slot_at_or_after(track, c.measure, c.beat) else {
            self.notes.info("No notes from here on to put lyrics under");
            return;
        };
        self.editor.goto(&self.doc.song.clone(), c.track, m, b);
        let (buffer, hyphen) = syllable_at(&self.doc.song.tracks[c.track], m, b);
        self.lyric_typing = Some(LyricTyping { track: c.track, buffer, hyphen, focus: true });
    }

    /// Write the field's syllable onto the caret's note (one undo step).
    fn commit_syllable(&mut self, text: &str, hyphen: bool) {
        let c = self.editor.caret;
        let Some(track) = self.doc.song.tracks.get(c.track) else { return };
        let Some((current, index)) = lyrics::edit_target(track, c.measure, c.beat) else { return };
        let new = lyrics::replace_syllable(&current, index, text, hyphen);
        let t = c.track;
        // typing nothing past the end of the lyrics adds nothing
        if text.is_empty() && index >= lyrics::syllables(&current.text).len() {
            return;
        }
        self.doc.edit_track("Lyrics", t, |s| {
            let l = &mut s.tracks[t].lyrics;
            if *l == new {
                return false;
            }
            *l = new;
            true
        });
    }

    /// Move the lyric field to the next (`forward`) or previous note.
    /// Returns false at either end of the track.
    fn move_lyric_field(&mut self, forward: bool) -> bool {
        let c = self.editor.caret;
        let song = self.doc.song.clone();
        let track = &song.tracks[c.track];
        let next = if forward { slot_after(track, c.measure, c.beat) } else { slot_before(track, c.measure, c.beat) };
        let Some((m, b)) = next else { return false };
        self.editor.goto(&song, c.track, m, b);
        let (buffer, hyphen) = syllable_at(track, m, b);
        if let Some(t) = &mut self.lyric_typing {
            t.buffer = buffer;
            t.hyphen = hyphen;
            t.focus = true;
        }
        true
    }

    /// The field over the lyric line; call once per frame after the score.
    pub(super) fn lyric_field(&mut self, ctx: &egui::Context) {
        let Some(state) = &self.lyric_typing else { return };
        let c = self.editor.caret;
        if state.track != c.track {
            self.lyric_typing = None;
            return;
        }
        let Some((pos, zoom)) = self.score.lyric_anchor(c.track, c.measure, c.beat) else { return };
        let tk = Tokens::for_dark(self.settings.dark);
        let mut buffer = state.buffer.clone();
        let focus = state.focus;
        let font = egui::FontId::proportional((tg_layout::LYRICS_SIZE * zoom).max(11.0));
        let id = egui::Id::unique("lyric_field");
        let resp = egui::Area::new(egui::Id::unique("lyric_field_area"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_CENTER)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(tk.surface)
                    .stroke(egui::Stroke::new(1.5, tk.accent))
                    .corner_radius(4.0)
                    .inner_margin(egui::Margin::symmetric(4, 1))
                    .show(ui, |ui| {
                        let w = ui.fonts_mut(|f| f.layout_no_wrap(buffer.clone(), font.clone(), egui::Color32::WHITE).size().x);
                        egui::TextEdit::singleline(&mut buffer)
                            .id(id)
                            .font(font.clone())
                            .frame(egui::Frame::NONE)
                            .desired_width((w + 14.0).max(36.0))
                            .align(egui::Align2::CENTER_CENTER)
                            .lock_focus(true)
                            .show(ui)
                            .response
                    })
                    .inner
            })
            .inner;
        if focus {
            resp.request_focus();
            if let Some(t) = &mut self.lyric_typing {
                t.focus = false;
            }
        }
        // what the keys asked for
        let (enter, escape, tab, shift) =
            ctx.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape), i.key_pressed(Key::Tab), i.modifiers.shift));
        let backspace_empty =
            buffer.is_empty() && state_buffer_was_empty(&self.lyric_typing) && ctx.input(|i| i.key_pressed(Key::Backspace));
        let hyphen_was = self.lyric_typing.as_ref().is_some_and(|t| t.hyphen);
        if let Some(cut) = buffer.find([' ', '-']) {
            // the separator ends this syllable: '-' joins it to the next one
            let hyphen = buffer[cut..].starts_with('-');
            let syl: String = buffer[..cut].to_string();
            self.commit_syllable(&syl, hyphen);
            if !self.move_lyric_field(true) {
                self.lyric_typing = None;
            }
            return;
        }
        if enter || escape || resp.lost_focus() && !tab {
            if enter || !escape {
                self.commit_syllable(&buffer, hyphen_was && !buffer.is_empty());
            }
            self.lyric_typing = None;
            return;
        }
        if tab {
            self.commit_syllable(&buffer, hyphen_was && !buffer.is_empty());
            if !self.move_lyric_field(!shift) && !shift {
                self.lyric_typing = None;
            }
            return;
        }
        if backspace_empty {
            self.commit_syllable("", false);
            self.move_lyric_field(false);
            return;
        }
        if let Some(t) = &mut self.lyric_typing {
            t.buffer = buffer;
        }
    }

    // ---------------------------------------------------------- the panel

    pub(super) fn open_lyrics_panel(&mut self) {
        self.lyric_typing = None;
        self.lyrics_panel.open = true;
    }

    /// Record the panel's edits so far as one undo step.
    pub(super) fn finish_lyrics_panel_edit(&mut self) {
        if let Some(before) = self.lyrics_panel.before.take() {
            self.doc.record_since("Lyrics", before);
        }
    }

    pub(super) fn lyrics_panel(&mut self, ctx: &egui::Context) {
        if !self.lyrics_panel.open {
            return;
        }
        let t = self.editor.caret.track.min(self.doc.song.tracks.len().saturating_sub(1));
        let song = self.doc.song.clone();
        let Some(track) = song.tracks.get(t) else { return };
        let mut open = true;
        let mut text = track.lyrics.text.clone();
        let mut from = track.lyrics.from.max(1);
        let measures = song.headers.len().max(1) as u32;
        let tk = Tokens::for_dark(self.settings.dark);
        let mut changed = false;
        let mut lost_focus = false;
        let mut type_in_score = false;
        egui::Window::new(format!("Lyrics · {}", track.name))
            .id(egui::Id::unique("lyrics_panel"))
            .open(&mut open)
            .default_width(380.0)
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Start at bar");
                    changed |= ui.add(egui::DragValue::new(&mut from).range(1..=measures)).changed();
                    ui.add_space(8.0);
                    if ui.button("Type in the score (Y)").clicked() {
                        type_in_score = true;
                    }
                });
                ui.add_space(4.0);
                let resp = ui.add(
                    egui::TextEdit::multiline(&mut text)
                        .desired_rows(10)
                        .desired_width(f32::INFINITY)
                        .hint_text("Type or paste the lyrics here…"),
                );
                changed |= resp.changed();
                lost_focus = resp.lost_focus();
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Spaces and line breaks move to the next note. A hyphen splits a word (gon-na), _ skips a note.")
                        .size(11.0)
                        .color(tk.text_muted),
                );
                // how the syllables fit the notes
                let preview = Track { lyrics: tg_model::Lyrics { from, text: text.clone() }, ..track.clone() };
                let syllables = lyrics::syllables(&text).len();
                let notes = lyrics::slots(&preview).count();
                let status = if syllables == 0 {
                    format!("{notes} notes from bar {from}")
                } else if syllables > notes {
                    format!("{syllables} syllables, {notes} notes from bar {from}: the last {} have no note", syllables - notes)
                } else {
                    format!("{syllables} syllables on {notes} notes from bar {from}")
                };
                let color = if syllables > notes { tk.danger } else { tk.text_muted };
                ui.label(RichText::new(status).size(11.0).color(color));
            });
        if changed {
            if self.lyrics_panel.before.is_none() {
                self.lyrics_panel.before = Some((*self.doc.song).clone());
            }
            self.doc.tweak(|s| s.tracks[t].lyrics = tg_model::Lyrics { from, text });
        }
        if lost_focus || !open {
            self.finish_lyrics_panel_edit();
        }
        if !open {
            self.lyrics_panel.open = false;
        }
        if type_in_score {
            self.lyrics_panel.open = false;
            self.start_lyric_typing();
        }
    }
}

fn state_buffer_was_empty(state: &Option<LyricTyping>) -> bool {
    state.as_ref().is_some_and(|t| t.buffer.is_empty())
}

/// The syllable on a beat and whether a hyphen follows it.
fn syllable_at(track: &Track, measure: usize, beat: usize) -> (String, bool) {
    lyrics::place(track).into_iter().find(|p| p.measure == measure && p.beat == beat).map(|p| (p.text, p.hyphen)).unwrap_or_default()
}

/// Beats that can take a syllable, in score order, from the first bar.
fn all_slots(track: &Track) -> impl Iterator<Item = (usize, usize)> + '_ {
    track
        .measures
        .iter()
        .enumerate()
        .flat_map(|(m, measure)| measure.beats.iter().enumerate().filter(|(_, b)| lyrics::takes_syllable(b)).map(move |(b, _)| (m, b)))
}

fn slot_at_or_after(track: &Track, measure: usize, beat: usize) -> Option<(usize, usize)> {
    all_slots(track).find(|&s| s >= (measure, beat))
}

fn slot_after(track: &Track, measure: usize, beat: usize) -> Option<(usize, usize)> {
    all_slots(track).find(|&s| s > (measure, beat))
}

fn slot_before(track: &Track, measure: usize, beat: usize) -> Option<(usize, usize)> {
    all_slots(track).take_while(|&s| s < (measure, beat)).last()
}
