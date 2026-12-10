//! File > Print (Ctrl+P): a live preview of the printed pages next to the
//! options that shape them. Every option change re-lays out the pages at
//! once (a few milliseconds), and only the pages in view are painted.
//! "Export PDF…" and "Print…" hand the same [`Pages`] to the PDF writer or
//! the Windows printer, so what the preview shows is what comes out.

use crate::egui_canvas::EguiCanvas;
use crate::ui_kit::{Tokens, widgets};
use egui::{Color32, RichText, Sense, Stroke, vec2};
use serde::{Deserialize, Serialize};
use tg_model::Song;
use tg_render::page::{Pages, Paper, PrintOptions};
use tg_render::{Scaled, pt};

/// Print choices remembered between sessions (the track choice is not:
/// it follows the song).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrintPrefs {
    pub letter: bool,
    pub size: f32,
    pub notation: bool,
    pub tab: bool,
    pub lyrics: bool,
    pub diagrams_in_score: bool,
    pub title_block: bool,
    pub chord_list: bool,
    pub footer: bool,
    pub credit: bool,
}

impl Default for PrintPrefs {
    fn default() -> Self {
        let o = PrintOptions::new(Vec::new());
        PrintPrefs {
            letter: false,
            size: o.size,
            notation: o.notation,
            tab: o.tab,
            lyrics: o.lyrics,
            diagrams_in_score: o.diagrams_in_score,
            title_block: o.title_block,
            chord_list: o.chord_list,
            footer: o.footer,
            credit: o.credit,
        }
    }
}

impl PrintPrefs {
    pub(crate) fn options(&self, tracks: Vec<usize>) -> PrintOptions {
        PrintOptions {
            notation: self.notation,
            tab: self.tab,
            lyrics: self.lyrics,
            diagrams_in_score: self.diagrams_in_score,
            title_block: self.title_block,
            chord_list: self.chord_list,
            footer: self.footer,
            credit: self.credit,
            paper: if self.letter { Paper::Letter } else { Paper::A4 },
            size: self.size,
            ..PrintOptions::new(tracks)
        }
    }
}

pub enum PrintAction {
    ExportPdf,
    Print,
}

#[derive(Default)]
pub struct PrintWindow {
    pub open: bool,
    /// Tracks to print, in song order.
    tracks: Vec<bool>,
    cache: Option<(u64, PrintOptions, Pages)>,
}

impl PrintWindow {
    /// Open with the given track selected, or in multi-track view every
    /// track the view shows (`hidden` ones left out).
    pub fn open(&mut self, song: &Song, current: usize, all: bool, hidden: &[usize]) {
        self.tracks = (0..song.tracks.len()).map(|t| (all && !hidden.contains(&t)) || t == current).collect();
        self.cache = None;
        self.open = true;
    }

    /// The pages for the current choices (cached per song revision and options).
    pub fn pages(&mut self, song: &Song, revision: u64, prefs: &PrintPrefs) -> &Pages {
        if self.tracks.len() != song.tracks.len() {
            self.tracks.resize(song.tracks.len(), false);
        }
        if !self.tracks.iter().any(|&t| t) && !self.tracks.is_empty() {
            self.tracks[0] = true;
        }
        let tracks: Vec<usize> = self.tracks.iter().enumerate().filter(|(_, on)| **on).map(|(i, _)| i).collect();
        let options = prefs.options(tracks);
        if self.cache.as_ref().is_none_or(|(r, o, _)| *r != revision || *o != options) {
            let pages = Pages::new(song, &options);
            self.cache = Some((revision, options, pages));
        }
        &self.cache.as_ref().expect("just set").2
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        song: &Song,
        revision: u64,
        prefs: &mut PrintPrefs,
        dark: bool,
        music_font: bool,
    ) -> Option<PrintAction> {
        if !self.open {
            return None;
        }
        let tk = Tokens::for_dark(dark);
        let mut open = true;
        let mut action = None;
        let screen = ctx.content_rect();
        egui::Window::new("Print")
            .id(egui::Id::unique("print_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size(vec2((screen.width() * 0.86).min(1180.0), (screen.height() * 0.88).min(900.0)))
            .default_pos(screen.center() - vec2((screen.width() * 0.43).min(590.0), (screen.height() * 0.44).min(450.0)))
            .show(ctx, |ui| {
                egui::Panel::right("print_options").exact_size(250.0).resizable(false).show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        action = self.options_ui(ui, song, prefs, &tk);
                    });
                });
                egui::CentralPanel::default().frame(egui::Frame::new().fill(tk.canvas)).show(ui, |ui| {
                    let pages = self.pages(song, revision, prefs);
                    preview(ui, pages, song, music_font);
                });
            });
        if !open {
            self.open = false;
        }
        action
    }

    fn options_ui(&mut self, ui: &mut egui::Ui, song: &Song, prefs: &mut PrintPrefs, tk: &Tokens) -> Option<PrintAction> {
        let mut action = None;
        let pages = self.cache.as_ref().map_or(0, |c| c.2.len());
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let print =
                egui::Button::new(RichText::new("Print…").color(Color32::WHITE).strong()).fill(tk.accent).min_size(vec2(110.0, 30.0));
            let tip = if cfg!(windows) {
                "Choose a printer and print these pages"
            } else {
                "Open these pages in your PDF viewer and print from there (printer, copies, page range)"
            };
            if ui.add(print).on_hover_text(tip).clicked() {
                action = Some(PrintAction::Print);
            }
            if ui.add(egui::Button::new("Export PDF…").min_size(vec2(110.0, 30.0))).clicked() {
                action = Some(PrintAction::ExportPdf);
            }
        });
        ui.label(RichText::new(format!("{pages} page{}", if pages == 1 { "" } else { "s" })).color(tk.text_muted).size(11.5));

        widgets::section(ui, "TRACKS");
        for (t, track) in song.tracks.iter().enumerate() {
            if let Some(on) = self.tracks.get_mut(t) {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(4.0, 14.0), Sense::hover());
                    ui.painter().rect_filled(r, 1.0, Color32::from_rgb(track.color.r, track.color.g, track.color.b));
                    ui.checkbox(on, &track.name);
                });
            }
        }
        ui.horizontal(|ui| {
            if ui.small_button("All").clicked() {
                self.tracks.iter_mut().for_each(|t| *t = true);
            }
            if ui.small_button("None but the first").clicked() {
                self.tracks.iter_mut().enumerate().for_each(|(i, t)| *t = i == 0);
            }
        });

        widgets::section(ui, "SHOW");
        ui.horizontal(|ui| {
            let mut mode = match (prefs.notation, prefs.tab) {
                (true, true) => 0,
                (true, false) => 1,
                _ => 2,
            };
            let before = mode;
            ui.selectable_value(&mut mode, 0, "Both");
            ui.selectable_value(&mut mode, 1, "Notation");
            ui.selectable_value(&mut mode, 2, "Tab");
            if mode != before {
                (prefs.notation, prefs.tab) = match mode {
                    0 => (true, true),
                    1 => (true, false),
                    _ => (false, true),
                };
            }
        });
        ui.checkbox(&mut prefs.lyrics, "Lyrics");
        ui.checkbox(&mut prefs.diagrams_in_score, "Chord diagrams above the staff");

        widgets::section(ui, "PAGE");
        ui.checkbox(&mut prefs.title_block, "Title, artist and credits");
        ui.checkbox(&mut prefs.chord_list, "Chord diagrams on page 1");
        ui.checkbox(&mut prefs.footer, "Page numbers and footer");
        ui.add_enabled(prefs.footer, egui::Checkbox::new(&mut prefs.credit, "\"Made with RustGuitar\" credit"));

        widgets::section(ui, "PAPER");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut prefs.letter, false, "A4");
            ui.selectable_value(&mut prefs.letter, true, "Letter");
        });
        ui.horizontal(|ui| {
            ui.label("Size");
            let mut pct = (prefs.size * 100.0).round();
            if ui.add(egui::Slider::new(&mut pct, 60.0..=140.0).step_by(5.0).suffix("%")).changed() {
                prefs.size = pct / 100.0;
            }
        });
        action
    }
}

/// The pages stacked vertically, scaled to the panel width, with a shadow.
fn preview(ui: &mut egui::Ui, pages: &Pages, song: &Song, music_font: bool) {
    let (pw, ph) = pages.page_size();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show_viewport(ui, |ui, viewport| {
        let avail = ui.available_width();
        let gap = 24.0;
        let scale = ((avail - 2.0 * gap) / pw).clamp(0.3, 2.0);
        let (w, h) = (pw * scale, ph * scale);
        let total = gap + pages.len() as f32 * (h + gap);
        let (resp, painter) = ui.allocate_painter(vec2(avail, total), Sense::hover());
        let x0 = resp.rect.min.x + (avail - w) / 2.0;
        for i in 0..pages.len() {
            let top = gap + i as f32 * (h + gap);
            // only pages in view are painted
            if top > viewport.max.y || top + h < viewport.min.y {
                continue;
            }
            let rect = egui::Rect::from_min_size(egui::pos2(x0, resp.rect.min.y + top), vec2(w, h));
            painter.rect_filled(rect.translate(vec2(0.0, 3.0)).expand(2.0), 3.0, Color32::from_black_alpha(40));
            let clipped = painter.with_clip_rect(rect);
            let canvas = EguiCanvas::new(&clipped);
            let scaled = Scaled { inner: &canvas, offset: pt(rect.min.x, rect.min.y), scale, stroke: scale };
            pages.draw(&scaled, song, i, music_font);
            painter.rect_stroke(rect, 0.0, Stroke::new(0.5, Color32::from_gray(160)), egui::StrokeKind::Outside);
        }
    });
}
