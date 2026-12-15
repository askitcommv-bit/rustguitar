//! Small widgets with the app's look: icon buttons and toggles, chips,
//! section labels, pills. They react in the same frame as the input
//! (hover and pressed states), as the playbook asks.

use super::{Icon, Tokens, icons};
use egui::{Align2, Color32, FontId, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, vec2};

/// Square icon button that shows its background only when hovered.
pub fn icon_button(ui: &mut Ui, icon: Icon, tip: &str) -> Response {
    icon_widget(ui, icon, false, true, 28.0).on_hover_text(tip)
}

/// Icon button that can be disabled.
pub fn icon_button_enabled(ui: &mut Ui, enabled: bool, icon: Icon, tip: &str) -> Response {
    icon_widget(ui, icon, false, enabled, 28.0).on_hover_text(tip)
}

/// Icon toggle: accent tint when on.
pub fn icon_toggle(ui: &mut Ui, on: &mut bool, icon: Icon, tip: &str) -> Response {
    let mut r = icon_widget(ui, icon, *on, true, 28.0).on_hover_text(tip);
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    r
}

/// Icon button that shows an on/off state but doesn't toggle it itself
/// (e.g. it opens a popup).
pub fn icon_state_button(ui: &mut Ui, icon: Icon, on: bool, tip: &str) -> Response {
    icon_widget(ui, icon, on, true, 28.0).on_hover_text(tip)
}

/// The round primary play/pause button.
pub fn play_button(ui: &mut Ui, playing: bool, tip: &str) -> Response {
    let t = Tokens::of(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if r.is_pointer_button_down_on() {
            t.accent.gamma_multiply(0.8)
        } else if r.hovered() {
            t.accent.gamma_multiply(1.1)
        } else {
            t.accent
        };
        ui.painter().circle_filled(rect.center(), 16.0, fill);
        let icon = if playing { Icon::Pause } else { Icon::Play };
        let ir = egui::Rect::from_center_size(rect.center() + vec2(if playing { 0.0 } else { 1.0 }, 0.0), Vec2::splat(15.0));
        icons::paint(ui.painter(), ir, icon, Color32::WHITE);
    }
    r.on_hover_text(tip)
}

fn icon_widget(ui: &mut Ui, icon: Icon, on: bool, enabled: bool, size: f32) -> Response {
    let t = Tokens::of(ui);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(size), sense);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let pressed = r.is_pointer_button_down_on();
        let bg = if on {
            Some(t.accent_soft)
        } else if enabled && (r.hovered() || pressed) {
            Some(if pressed { t.control_hover } else { t.control })
        } else {
            None
        };
        if let Some(bg) = bg {
            p.rect_filled(rect, 6.0, bg);
        }
        let color = match (enabled, on, r.hovered()) {
            (false, _, _) => t.text_muted.gamma_multiply(0.45),
            (true, true, _) => t.accent,
            (true, false, true) => t.text,
            (true, false, false) => t.text_muted.lerp_to_gamma(t.text, 0.45),
        };
        icons::paint(p, rect.shrink(size * 0.22), icon, color);
    }
    r
}

/// A flash around `rect` at the start of each beat that fades out over the
/// first third of the beat. `frac` is the position inside the beat (0..1);
/// the downbeat flashes in the accent colour and a little larger.
pub fn beat_pulse(ui: &Ui, rect: egui::Rect, downbeat: bool, frac: f32) {
    let strength = (1.0 - frac / 0.33).clamp(0.0, 1.0);
    if strength <= 0.0 {
        return;
    }
    let t = Tokens::of(ui);
    let color = if downbeat { t.accent } else { t.text_muted };
    let grow = if downbeat { 3.0 } else { 1.5 } * strength;
    let p = ui.painter();
    p.rect_filled(rect.expand(grow), 7.0, color.gamma_multiply(0.22 * strength));
    p.rect_stroke(rect.expand(grow), 7.0, egui::Stroke::new(1.5, color.gamma_multiply(strength)), egui::StrokeKind::Outside);
}

/// Small muted uppercase label above a group of controls.
pub fn section(ui: &mut Ui, title: &str) {
    let t = Tokens::of(ui);
    ui.add_space(6.0);
    ui.label(RichText::new(title.to_uppercase()).size(10.5).color(t.text_muted).strong());
    ui.add_space(1.0);
}

/// A compact selectable chip. `font` lets callers use the music font for
/// note glyphs.
pub fn chip(ui: &mut Ui, label: &str, font: Option<FontId>, selected: bool, enabled: bool, tip: &str) -> Response {
    chip_sized(ui, label, font, selected, enabled, tip, 30.0)
}

/// A narrow chip for a single glyph (note values), so a row of them fits
/// the edit panel.
pub fn glyph_chip(ui: &mut Ui, glyph: &str, font: FontId, selected: bool, tip: &str) -> Response {
    chip_sized(ui, glyph, Some(font), selected, true, tip, 24.0)
}

fn chip_sized(ui: &mut Ui, label: &str, font: Option<FontId>, selected: bool, enabled: bool, tip: &str, min_w: f32) -> Response {
    let t = Tokens::of(ui);
    let font = font.unwrap_or_else(|| FontId::proportional(12.5));
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, t.text);
    let size = vec2((galley.size().x + 12.0).max(min_w), 26.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, r) = ui.allocate_exact_size(size, sense);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let hovered = enabled && r.hovered();
        let (bg, fg) = if selected {
            (t.accent_soft, t.accent)
        } else if hovered {
            (t.control_hover, t.text)
        } else {
            (t.control, if enabled { t.text } else { t.text_muted.gamma_multiply(0.6) })
        };
        p.rect_filled(rect, 6.0, bg);
        if selected {
            p.rect_stroke(rect, 6.0, Stroke::new(1.0, t.accent.gamma_multiply(0.7)), StrokeKind::Inside);
        }
        let pos = rect.center() - galley.size() / 2.0;
        p.galley_with_override_text_color(pos, galley, fg);
    }
    r.on_hover_text(tip)
}

/// Chip showing an icon instead of text.
pub fn icon_chip(ui: &mut Ui, icon: Icon, selected: bool, tip: &str) -> Response {
    let t = Tokens::of(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(30.0, 26.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let (bg, fg) = if selected {
            (t.accent_soft, t.accent)
        } else if r.hovered() {
            (t.control_hover, t.text)
        } else {
            (t.control, t.text)
        };
        p.rect_filled(rect, 6.0, bg);
        icons::paint(p, egui::Rect::from_center_size(rect.center(), Vec2::splat(14.0)), icon, fg);
    }
    r.on_hover_text(tip)
}

/// Round-cornered on/off pill (mute / solo).
pub fn pill(ui: &mut Ui, label: &str, on: bool, on_color: Color32, tip: &str) -> Response {
    let t = Tokens::of(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(22.0, 18.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let (bg, fg) = if on {
            (on_color, Color32::WHITE)
        } else if r.hovered() {
            (t.control_hover, t.text)
        } else {
            (t.control, t.text_muted)
        };
        p.rect_filled(rect, 5.0, bg);
        p.text(rect.center(), Align2::CENTER_CENTER, label, FontId::proportional(10.5), fg);
    }
    r.on_hover_text(tip)
}

/// Monospace readout in a rounded well (playback time). It is at least as
/// wide as `widest`, a sample of its longest usual text, so a value gaining a
/// digit does not shift the toolbar around it.
pub fn readout(ui: &mut Ui, text: &str, widest: &str) -> Response {
    let t = Tokens::of(ui);
    let font = FontId::monospace(13.5);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), t.text);
    let size = vec2(galley.size().x.max(text_width(ui, widest, font)) + 20.0, 28.0);
    let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, 7.0, t.control);
        p.galley(rect.center() - galley.size() / 2.0, galley, t.text);
    }
    r
}

/// Width of `text` laid out on one line in `font`.
pub fn text_width(ui: &Ui, text: &str, font: FontId) -> f32 {
    ui.painter().layout_no_wrap(text.to_owned(), font, Color32::WHITE).size().x
}

/// Slim sliders (small round handle) for the rest of this `Ui`.
pub fn compact_slider_style(ui: &mut Ui, width: f32) {
    let s = ui.spacing_mut();
    s.slider_width = width;
    s.interact_size.y = 16.0;
}

/// Thin vertical divider between toolbar groups.
pub fn divider(ui: &mut Ui) {
    let t = Tokens::of(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, 20.0), Sense::hover());
    ui.painter().vline(rect.center().x, rect.y_range(), Stroke::new(1.0, t.border));
}
